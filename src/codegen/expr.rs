use cranelift_codegen::ir::condcodes::FloatCC;
use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{DataDescription, Module};

use crate::analysis::VarKind;
use crate::ast::{BinOp, Expr, LogicalOp, UpdateOp};

use super::Codegen;
use super::runtime::OBJ_STRING;

#[derive(Clone, Copy)]
pub(super) enum Val {
    F64(Value),
    Dyn(Value),
}

fn emit_f64_cmp(builder: &mut FunctionBuilder, op: BinOp, lhs: Value, rhs: Value) -> Value {
    let cc = match op {
        BinOp::Lt => FloatCC::LessThan,
        BinOp::Le => FloatCC::LessThanOrEqual,
        BinOp::Gt => FloatCC::GreaterThan,
        BinOp::Ge => FloatCC::GreaterThanOrEqual,
        BinOp::Eq => FloatCC::Equal,
        BinOp::Ne => FloatCC::NotEqual,
        _ => unreachable!(),
    };
    builder.ins().fcmp(cc, lhs, rhs)
}

fn emit_f64_truthy(builder: &mut FunctionBuilder, f: Value) -> Value {
    // JS truthiness for numbers: false on +0.0, -0.0, and NaN
    let zero = builder.ins().f64const(0.0);
    let is_not_nan = builder.ins().fcmp(FloatCC::Equal, f, f);
    let is_ne_zero = builder.ins().fcmp(FloatCC::NotEqual, f, zero);
    builder.ins().band(is_not_nan, is_ne_zero)
}

impl Codegen {
    fn emit_static_string(&mut self, builder: &mut FunctionBuilder, text: &str) -> Value {
        let bytes = text.as_bytes();
        let len = u32::try_from(bytes.len()).expect("String literal exceeds u32::MAX");
        let mut raw = Vec::with_capacity(16 + bytes.len() + 1);
        raw.extend_from_slice(&u32::MAX.to_ne_bytes());
        raw.extend_from_slice(&OBJ_STRING.to_ne_bytes());
        raw.extend_from_slice(&len.to_ne_bytes());
        raw.extend_from_slice(&0u32.to_ne_bytes());
        raw.extend_from_slice(bytes);
        raw.push(0);

        let mut data_desc = DataDescription::new();
        data_desc.set_align(8);
        data_desc.define(raw.into_boxed_slice());

        let data_id = self.module.declare_anonymous_data(false, false).unwrap();
        self.module.define_data(data_id, &data_desc).unwrap();

        let local_data = self.module.declare_data_in_func(data_id, builder.func);
        builder.ins().symbol_value(types::I64, local_data)
    }

    fn compile_args(&mut self, builder: &mut FunctionBuilder, args: &[Expr]) -> Vec<Val> {
        let mut vals = Vec::with_capacity(args.len());
        for arg in args {
            vals.push(self.compile_expr(builder, arg));
        }
        vals
    }

    pub(super) fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Val {
        match expr {
            Expr::Int(n) => Val::F64(builder.ins().f64const(*n as f64)),
            Expr::Float(n) => Val::F64(builder.ins().f64const(*n)),
            Expr::Bool(b) => {
                let raw = builder.ins().iconst(types::I8, *b as i64);
                Val::Dyn(self.tag_bool(builder, raw))
            }
            Expr::Not(inner) => {
                let truthy = self.compile_cond(builder, inner);
                let inverted = builder.ins().bxor_imm_s(truthy, 1);
                Val::Dyn(self.tag_bool(builder, inverted))
            }
            Expr::Str(text) => Val::Dyn(self.emit_static_string(builder, text)),
            Expr::Ident(name) => {
                let (var, kind) = self.resolve_var(name);
                let val = builder.use_var(var);
                match kind {
                    VarKind::F64 => Val::F64(val),
                    VarKind::Dynamic => {
                        self.emit_retain(builder, val);
                        Val::Dyn(val)
                    }
                }
            }
            Expr::Assign { name, value } => {
                let new_val = self.compile_expr(builder, value);
                let (var, kind) = self.resolve_var(name);
                match kind {
                    VarKind::F64 => {
                        let raw = match new_val {
                            Val::F64(v) => v,
                            Val::Dyn(_) => {
                                unreachable!("Pre-pass guaranteed numeric assign for '{name}'")
                            }
                        };
                        builder.def_var(var, raw);
                        Val::F64(raw)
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
            Expr::Binary { left, op, right } => {
                let lhs = self.compile_expr(builder, left);
                let rhs = self.compile_expr(builder, right);

                if let (Val::F64(l), Val::F64(r)) = (lhs, rhs) {
                    return match op {
                        BinOp::Add => Val::F64(builder.ins().fadd(l, r)),
                        BinOp::Sub => Val::F64(builder.ins().fsub(l, r)),
                        BinOp::Mul => Val::F64(builder.ins().fmul(l, r)),
                        BinOp::Div => Val::F64(builder.ins().fdiv(l, r)),
                        BinOp::Lt
                        | BinOp::Le
                        | BinOp::Gt
                        | BinOp::Ge
                        | BinOp::Eq
                        | BinOp::Ne => {
                            let cmp = emit_f64_cmp(builder, *op, l, r);
                            Val::Dyn(self.tag_bool(builder, cmp))
                        }
                    };
                }

                let lhs_tagged = self.val_to_dyn(builder, lhs);
                let rhs_tagged = self.val_to_dyn(builder, rhs);

                let result = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                        let func_id = match op {
                            BinOp::Add => self.rt.add_num_id,
                            BinOp::Sub => self.rt.sub_num_id,
                            BinOp::Mul => self.rt.mul_num_id,
                            BinOp::Div => self.rt.div_num_id,
                            _ => unreachable!(),
                        };
                        let callee = self.module.declare_func_in_func(func_id, builder.func);
                        let call = builder.ins().call(callee, &[lhs_tagged, rhs_tagged]);
                        builder.inst_results(call)[0]
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => {
                        let cmp = self.emit_dyn_cmp(builder, *op, lhs_tagged, rhs_tagged);
                        self.tag_bool(builder, cmp)
                    }
                };

                self.emit_release(builder, lhs_tagged);
                self.emit_release(builder, rhs_tagged);
                Val::Dyn(result)
            }
            // TEMPORARY: Dedicated lowering until `console.log` resolves as a builtin function
            // intrinsic (which will still lower direct calls straight to rt_print_* / rt_console_log*
            // after `compile_args` to avoid boxing F64 args or allocating an args array).
            Expr::ConsoleLog(args) => {
                let vals = self.compile_args(builder, args);

                if vals.is_empty() {
                    let callee = self
                        .module
                        .declare_func_in_func(self.rt.print_newline_id, builder.func);
                    builder.ins().call(callee, &[]);
                } else {
                    let last_idx = vals.len() - 1;
                    for (idx, val) in vals.into_iter().enumerate() {
                        let is_last = idx == last_idx;
                        match val {
                            Val::F64(v) => {
                                if is_last {
                                    let callee = self
                                        .module
                                        .declare_func_in_func(self.rt.print_f64_id, builder.func);
                                    builder.ins().call(callee, &[v]);
                                } else {
                                    let sep = builder.ins().iconst(types::I32, b' ' as i64);
                                    let callee = self.module.declare_func_in_func(
                                        self.rt.print_f64_sep_id,
                                        builder.func,
                                    );
                                    builder.ins().call(callee, &[v, sep]);
                                }
                            }
                            Val::Dyn(v) => {
                                if is_last {
                                    let callee = self
                                        .module
                                        .declare_func_in_func(self.rt.console_log_id, builder.func);
                                    builder.ins().call(callee, &[v]);
                                } else {
                                    let sep = builder.ins().iconst(types::I32, b' ' as i64);
                                    let callee = self.module.declare_func_in_func(
                                        self.rt.console_log_sep_id,
                                        builder.func,
                                    );
                                    builder.ins().call(callee, &[v, sep]);
                                }
                                self.emit_release(builder, v);
                            }
                        }
                    }
                }

                Val::Dyn(builder.ins().iconst(types::I64, 0))
            }
            Expr::Logical { left, op, right } => {
                let lhs = self.compile_expr(builder, left);
                let (lhs_val, truthy) = match lhs {
                    Val::F64(f) => {
                        let t = emit_f64_truthy(builder, f);
                        let tagged = self.val_to_dyn(builder, lhs);
                        (tagged, t)
                    }
                    Val::Dyn(v) => (v, self.is_truthy(builder, v)),
                };

                let rhs_block = builder.create_block();
                let merge_block = builder.create_block();
                builder.append_block_param(merge_block, types::I64);

                match op {
                    LogicalOp::And => {
                        builder
                            .ins()
                            .brif(truthy, rhs_block, &[], merge_block, &[lhs_val.into()]);
                    }
                    LogicalOp::Or => {
                        builder
                            .ins()
                            .brif(truthy, merge_block, &[lhs_val.into()], rhs_block, &[]);
                    }
                }

                builder.seal_block(rhs_block);
                builder.switch_to_block(rhs_block);
                self.emit_release(builder, lhs_val);

                let rhs = self.compile_expr(builder, right);
                let rhs_val = self.val_to_dyn(builder, rhs);
                builder.ins().jump(merge_block, &[rhs_val.into()]);

                builder.seal_block(merge_block);
                builder.switch_to_block(merge_block);
                Val::Dyn(builder.block_params(merge_block)[0])
            }
            Expr::Update { name, op, prefix } => {
                let (var, kind) = self.resolve_var(name);
                match kind {
                    VarKind::F64 => {
                        let old_val = builder.use_var(var);
                        let one = builder.ins().f64const(1.0);
                        let new_val = match op {
                            UpdateOp::Inc => builder.ins().fadd(old_val, one),
                            UpdateOp::Dec => builder.ins().fsub(old_val, one),
                        };
                        builder.def_var(var, new_val);
                        Val::F64(if *prefix { new_val } else { old_val })
                    }
                    VarKind::Dynamic => {
                        let old_tagged = builder.use_var(var);
                        let one_raw = builder.ins().iconst(types::I32, 1);
                        let one_tagged = self.tag_i32(builder, one_raw);

                        let func_id = match op {
                            UpdateOp::Inc => self.rt.add_num_id,
                            UpdateOp::Dec => self.rt.sub_num_id,
                        };
                        let callee = self.module.declare_func_in_func(func_id, builder.func);
                        let call = builder.ins().call(callee, &[old_tagged, one_tagged]);
                        let new_tagged = builder.inst_results(call)[0];

                        builder.def_var(var, new_tagged);

                        if *prefix {
                            self.emit_retain(builder, new_tagged);
                            self.emit_release(builder, old_tagged);
                            Val::Dyn(new_tagged)
                        } else {
                            Val::Dyn(old_tagged)
                        }
                    }
                }
            }
            Expr::Call { name, args } => {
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
                            Val::Dyn(_) => {
                                unreachable!("Analysis guaranteed numeric argument for '{name}'")
                            }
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
                    VarKind::Dynamic => Val::Dyn(res),
                }
            }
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
                Val::Dyn(v) => {
                    let truthy = self.is_truthy(builder, v);
                    self.emit_release(builder, v);
                    truthy
                }
            },
        }
    }
}
