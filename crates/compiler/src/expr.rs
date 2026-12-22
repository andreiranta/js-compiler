use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;

use analysis::VarKind;
use ast::{BinOp, Expr, LogicalOp};

use super::Codegen;
use super::number::{emit_f64_cmp, emit_f64_truthy};

#[derive(Clone, Copy)]
pub(super) enum Val {
    F64(Value),
    ArrF64(Value),
    ArrDyn(Value),
    Dyn(Value),
}

impl Codegen {
    pub(super) fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Val {
        match expr {
            Expr::Int(n) => Val::F64(builder.ins().f64const(*n as f64)),
            Expr::Float(n) => Val::F64(builder.ins().f64const(*n)),
            Expr::Bool(b) => self.compile_bool(builder, *b),
            Expr::Not(inner) => self.compile_not(builder, inner),
            Expr::Str(text) => Val::Dyn(self.emit_static_string(builder, text)),
            Expr::Ident(name) => self.compile_ident(builder, name),
            Expr::Assign { name, value } => self.compile_assign(builder, name, value),
            Expr::Call { name, args } => self.compile_call(builder, name, args),
            Expr::Logical { left, op, right } => self.compile_logical(builder, left, op, right),
            Expr::ConsoleLog(args) => self.compile_console_log(builder, args),
            Expr::Binary { left, op, right } => self.compile_binary(builder, left, op, right),
            Expr::Update { name, op, prefix } => self.compile_update(builder, name, op, prefix),
            Expr::ArrayLit { site, elements } => self.compile_array_lit(builder, site, elements),
            Expr::NewArray { site: _, length } => self.compile_new_array(builder, length),
            Expr::Index { object, index } => self.compile_array_get(builder, object, index),
            Expr::IndexAssign {
                object,
                index,
                value,
            } => self.compile_array_set(builder, object, index, value),
            Expr::Member { object, prop } => self.compile_member(builder, object, prop),
            Expr::MethodCall {
                object,
                method,
                args,
            } => self.compile_push(builder, object, method, args),
        }
    }

    fn compile_ident(&mut self, builder: &mut FunctionBuilder, name: &str) -> Val {
        let (var, kind) = self.resolve_var(name);
        let val = builder.use_var(var);
        match kind {
            VarKind::F64 => Val::F64(val),
            VarKind::ArrF64 => {
                self.emit_retain(builder, val);
                Val::ArrF64(val)
            }
            VarKind::ArrDyn => {
                self.emit_retain(builder, val);
                Val::ArrDyn(val)
            }
            VarKind::Dynamic => {
                self.emit_retain(builder, val);
                Val::Dyn(val)
            }
        }
    }

    fn compile_assign(&mut self, builder: &mut FunctionBuilder, name: &str, value: &Expr) -> Val {
        let new_val = self.compile_expr(builder, value);
        let (var, kind) = self.resolve_var(name);
        match kind {
            VarKind::F64 => {
                let raw = match new_val {
                    Val::F64(v) => v,
                    _ => unreachable!("Pre-pass guaranteed numeric assign for '{name}'"),
                };
                builder.def_var(var, raw);
                Val::F64(raw)
            }
            VarKind::ArrF64 | VarKind::ArrDyn => {
                let ptr = match (kind, new_val) {
                    (VarKind::ArrF64, Val::ArrF64(v)) | (VarKind::ArrDyn, Val::ArrDyn(v)) => v,
                    _ => unreachable!("Pre-pass guaranteed matching array assign for '{name}'"),
                };
                let old_val = builder.use_var(var);
                self.emit_retain(builder, ptr);
                self.emit_release(builder, old_val);
                builder.def_var(var, ptr);
                match kind {
                    VarKind::ArrF64 => Val::ArrF64(ptr),
                    VarKind::ArrDyn => Val::ArrDyn(ptr),
                    _ => unreachable!(),
                }
            }
            VarKind::Dynamic => {
                let tagged = self.val_to_dyn(builder, new_val);
                let old_val = builder.use_var(var);
                self.emit_retain(builder, tagged);
                self.emit_release(builder, old_val);
                builder.def_var(var, tagged);
                Val::Dyn(tagged)
            }
        }
    }

    pub(super) fn compile_args(
        &mut self,
        builder: &mut FunctionBuilder,
        args: &[Expr],
    ) -> Vec<Val> {
        let mut vals = Vec::with_capacity(args.len());
        for arg in args {
            vals.push(self.compile_expr(builder, arg));
        }
        vals
    }

    fn compile_call(&mut self, builder: &mut FunctionBuilder, name: &str, args: &[Expr]) -> Val {
        let (func_id, param_kinds, ret_kind) = {
            let info = self
                .funcs
                .get(name)
                .unwrap_or_else(|| panic!("Compile error: Undefined function '{name}'"));
            (info.id, info.params.clone(), info.ret)
        };
        if args.len() != param_kinds.len() {
            panic!(
                "Compile error: Function '{name}' expects {} arguments, got {}",
                param_kinds.len(),
                args.len()
            );
        }

        let evaluated = self.compile_args(builder, args);
        let mut arg_vals = Vec::with_capacity(evaluated.len());
        for (val, param_kind) in evaluated.into_iter().zip(&param_kinds) {
            let raw = match param_kind {
                VarKind::F64 => match val {
                    Val::F64(v) => v,
                    _ => unreachable!("Analysis guaranteed numeric argument for '{name}'"),
                },
                VarKind::ArrF64 => match val {
                    Val::ArrF64(v) => v,
                    _ => unreachable!("Analysis guaranteed ArrF64 argument for '{name}'"),
                },
                VarKind::ArrDyn => match val {
                    Val::ArrDyn(v) => v,
                    _ => unreachable!("Analysis guaranteed ArrDyn argument for '{name}'"),
                },
                VarKind::Dynamic => self.val_to_dyn(builder, val),
            };
            arg_vals.push(raw);
        }

        let callee = self.module.declare_func_in_func(func_id, builder.func);
        let call = builder.ins().call(callee, &arg_vals);
        let res = builder.inst_results(call)[0];

        match ret_kind {
            VarKind::F64 => Val::F64(res),
            VarKind::ArrF64 => Val::ArrF64(res),
            VarKind::ArrDyn => Val::ArrDyn(res),
            VarKind::Dynamic => Val::Dyn(res),
        }
    }

    pub(super) fn compile_cond(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Value {
        match expr {
            Expr::Bool(b) => builder.ins().iconst(types::I8, *b as i64),
            Expr::Not(inner) => {
                let inner_truthy = self.compile_cond(builder, inner);
                builder.ins().bxor_imm_s(inner_truthy, 1)
            }
            Expr::Binary {
                left,
                op: op @ (BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne),
                right,
            } => {
                let lhs = self.compile_expr(builder, left);
                let rhs = self.compile_expr(builder, right);

                if let (Val::F64(l), Val::F64(r)) = (lhs, rhs) {
                    return emit_f64_cmp(builder, *op, l, r);
                }

                let lhs_tagged = self.val_to_dyn(builder, lhs);
                let rhs_tagged = self.val_to_dyn(builder, rhs);
                let res = self.emit_dyn_cmp(builder, *op, lhs_tagged, rhs_tagged);
                self.emit_release(builder, lhs_tagged);
                self.emit_release(builder, rhs_tagged);
                res
            }
            Expr::Logical { left, op, right } => {
                let lhs_truthy = self.compile_cond(builder, left);

                let rhs_block = builder.create_block();
                let merge_block = builder.create_block();
                builder.append_block_param(merge_block, types::I8);

                match op {
                    LogicalOp::And => {
                        builder.ins().brif(
                            lhs_truthy,
                            rhs_block,
                            &[],
                            merge_block,
                            &[lhs_truthy.into()],
                        );
                    }
                    LogicalOp::Or => {
                        builder.ins().brif(
                            lhs_truthy,
                            merge_block,
                            &[lhs_truthy.into()],
                            rhs_block,
                            &[],
                        );
                    }
                }

                builder.seal_block(rhs_block);
                builder.switch_to_block(rhs_block);
                let rhs_truthy = self.compile_cond(builder, right);
                builder.ins().jump(merge_block, &[rhs_truthy.into()]);

                builder.seal_block(merge_block);
                builder.switch_to_block(merge_block);
                builder.block_params(merge_block)[0]
            }
            _ => match self.compile_expr(builder, expr) {
                Val::F64(f) => emit_f64_truthy(builder, f),
                Val::ArrF64(v) | Val::ArrDyn(v) => {
                    self.emit_release(builder, v);
                    builder.ins().iconst(types::I8, 1)
                }
                Val::Dyn(v) => {
                    let truthy = self.is_truthy(builder, v);
                    self.emit_release(builder, v);
                    truthy
                }
            },
        }
    }
}
