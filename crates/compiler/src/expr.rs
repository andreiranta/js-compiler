use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;

use analysis::{
    BuiltinClass, ClassDef, GlobalConst, GlobalEntry, MemberType, MethodDef, MethodId, MethodKind, PropId, TsSpec, VarKind, find_method, find_prop, lookup_global, mangle_ts_method, resolve_global_expr,
};
use ast::{BinOp, Expr, LogicalOp};

use super::runtime::{TAG_NULL, TAG_UNDEFINED};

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
    fn resolve_global(&self, expr: &Expr) -> Option<GlobalEntry> {
        resolve_global_expr(expr, &|name| self.has_var(name))
    }

    fn compile_member(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
        prop: &str,
    ) -> Val {
        if let Some(entry) = self.resolve_global(object) {
            return match entry {
                GlobalEntry::GlobalThis => {
                    let target = lookup_global(prop).unwrap_or_else(|| {
                        panic!("Compile error: Property '{prop}' does not exist on 'globalThis'")
                    });
                    match target {
                        GlobalEntry::Const(c) => self.compile_global_const(builder, c),
                        GlobalEntry::GlobalThis | GlobalEntry::Namespace(_) => {
                            panic!(
                                "Compile error: 'globalThis.{prop}' cannot be used as a value yet"
                            );
                        }
                    }
                }
                GlobalEntry::Namespace(class) => {
                    panic!(
                        "Compile error: Unsupported static property '{}.{prop}'",
                        class.name
                    );
                }
                GlobalEntry::Const(c) => {
                    panic!(
                        "Compile error: Cannot read property '{prop}' of {}",
                        c.name()
                    );
                }
            };
        }
        let (_class, prop_def) = find_prop(prop).unwrap_or_else(|| {
            panic!("Compile error: Unsupported property '{prop}'")
        });
        match prop_def.id {
            PropId::Length => self.compile_length(builder, object),
        }
    }

    fn compile_method_call(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
        method: &str,
        args: &[Expr],
    ) -> Val {
        if let Some(entry) = self.resolve_global(object) {
            return match entry {
                GlobalEntry::GlobalThis => {
                    if lookup_global(method).is_some() {
                        panic!("Compile error: 'globalThis.{method}' is not callable");
                    }
                    panic!("Compile error: Property '{method}' does not exist on 'globalThis'");
                }
                GlobalEntry::Namespace(class) => {
                    let method_def = class.static_method(method).unwrap_or_else(|| {
                        panic!(
                            "Compile error: Unsupported static method '{}.{method}'",
                            class.name
                        )
                    });
                    if !method_def.accepts_argc(args.len()) {
                        panic!(
                            "Compile error: Method '{}.{method}' expects {} argument(s), got {}",
                            class.name,
                            method_def.arity_label(),
                            args.len()
                        );
                    }
                    match method_def.kind {
                        MethodKind::Native(MethodId::ConsoleLog) => {
                            self.compile_console_log(builder, args)
                        }
                        MethodKind::Ts => {
                            panic!(
                                "Compile error: Static TS method '{}.{method}' is not supported yet",
                                class.name
                            )
                        }
                    }
                }
                GlobalEntry::Const(c) => {
                    panic!(
                        "Compile error: Cannot call method '{method}' on {}",
                        c.name()
                    );
                }
            };
        }
        let (class, method_def) = find_method(method).unwrap_or_else(|| {
            panic!("Compile error: Unsupported method '{method}'")
        });
        if !method_def.accepts_argc(args.len()) {
            panic!(
                "Compile error: Method '{method}' expects {} argument(s), got {}",
                method_def.arity_label(),
                args.len()
            );
        }
        match method_def.kind {
            MethodKind::Native(id) => match id {
                MethodId::ConsoleLog => unreachable!("ConsoleLog is a static method"),
            },
            MethodKind::Ts => self.compile_ts_method_call(builder, class, method_def, object, args),
        }
    }

    fn compile_ts_method_call(
        &mut self,
        builder: &mut FunctionBuilder,
        class: &ClassDef,
        method_def: &MethodDef,
        object: &Expr,
        args: &[Expr],
    ) -> Val {
        let obj_val = self.compile_expr(builder, object);
        let arg_vals = self.compile_args(builder, args);
        let all_args_f64 = arg_vals.iter().all(|v| matches!(v, Val::F64(_)));

        let spec = match (class.kind, obj_val) {
            (BuiltinClass::Array, Val::ArrF64(_)) if all_args_f64 => TsSpec::F64,
            (BuiltinClass::Array, Val::ArrF64(_)) => TsSpec::ArrF64Dyn,
            (BuiltinClass::Array, Val::ArrDyn(_)) => TsSpec::ArrDyn,
            _ => TsSpec::Any,
        };

        let fn_name = mangle_ts_method(class.name, method_def.name, spec);
        let (func_id, param_kinds, ret_kind) = {
            let info = self
                .funcs
                .get(&fn_name)
                .unwrap_or_else(|| panic!("Compile error: Missing stdlib helper '{fn_name}'"));
            (info.id, info.params.clone(), info.ret)
        };
        if param_kinds.len() != 1 + arg_vals.len() {
            panic!(
                "Compile error: Stdlib helper '{fn_name}' expects {} params, got {}",
                param_kinds.len(),
                1 + arg_vals.len()
            );
        }

        let mut raw_args = Vec::with_capacity(param_kinds.len());
        for (val, param_kind) in std::iter::once(obj_val).chain(arg_vals).zip(&param_kinds) {
            let raw = match (param_kind, val) {
                (VarKind::F64, Val::F64(v)) => v,
                (VarKind::ArrF64, Val::ArrF64(v)) => v,
                (VarKind::ArrDyn, Val::ArrDyn(v)) => v,
                (VarKind::Dynamic, other) => self.val_to_dyn(builder, other),
                _ => panic!(
                    "Compile error: Argument type mismatch calling stdlib helper '{fn_name}'"
                ),
            };
            raw_args.push(raw);
        }

        let callee = self.module.declare_func_in_func(func_id, builder.func);
        let call = builder.ins().call(callee, &raw_args);
        let res = builder.inst_results(call)[0];

        let ret_val = match ret_kind {
            VarKind::F64 => Val::F64(res),
            VarKind::ArrF64 => Val::ArrF64(res),
            VarKind::ArrDyn => Val::ArrDyn(res),
            VarKind::Dynamic => Val::Dyn(res),
        };

        if method_def.ret == MemberType::F64 && !matches!(ret_val, Val::F64(_)) {
            panic!(
                "Compile error: Stdlib helper '{fn_name}' returned {ret_kind:?}, but contract expects F64"
            );
        }
        ret_val
    }

    pub(super) fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Val {
        match expr {
            Expr::Int(n) => Val::F64(builder.ins().f64const(*n as f64)),
            Expr::Float(n) => Val::F64(builder.ins().f64const(*n)),
            Expr::Bool(b) => self.compile_bool(builder, *b),
            Expr::Null => Val::Dyn(builder.ins().iconst(types::I64, TAG_NULL)),
            Expr::Not(inner) => self.compile_not(builder, inner),
            Expr::Str(text) => Val::Dyn(self.emit_static_string(builder, text)),
            Expr::Ident(name) => self.compile_ident(builder, name),
            Expr::Assign { name, value } => self.compile_assign(builder, name, value),
            Expr::Call { name, args } => self.compile_call(builder, name, args),
            Expr::Logical { left, op, right } => self.compile_logical(builder, left, op, right),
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
            } => self.compile_method_call(builder, object, method, args),
        }
    }

    fn compile_global_const(&self, builder: &mut FunctionBuilder, c: GlobalConst) -> Val {
        match c {
            GlobalConst::Undefined => Val::Dyn(builder.ins().iconst(types::I64, TAG_UNDEFINED)),
            GlobalConst::NaN => Val::F64(builder.ins().f64const(f64::NAN)),
            GlobalConst::Infinity => Val::F64(builder.ins().f64const(f64::INFINITY)),
        }
    }

    fn compile_ident(&mut self, builder: &mut FunctionBuilder, name: &str) -> Val {
        if !self.has_var(name) {
            if let Some(entry) = lookup_global(name) {
                return match entry {
                    GlobalEntry::Const(c) => self.compile_global_const(builder, c),
                    GlobalEntry::GlobalThis | GlobalEntry::Namespace(_) => {
                        panic!("Compile error: '{name}' cannot be used as a value yet")
                    }
                };
            }
        }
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
        if name == "__rt_array_push" {
            if args.len() != 2 {
                panic!(
                    "Compile error: '__rt_array_push' expects 2 arguments, got {}",
                    args.len()
                );
            }
            return self.compile_array_push(builder, &args[0], &args[1..]);
        }
        if name == "__rt_array_pop" {
            if args.len() != 1 {
                panic!(
                    "Compile error: '__rt_array_pop' expects 1 argument, got {}",
                    args.len()
                );
            }
            return self.compile_array_pop(builder, &args[0]);
        }
        if name == "__rt_array_shift" {
            if args.len() != 1 {
                panic!(
                    "Compile error: '__rt_array_shift' expects 1 argument, got {}",
                    args.len()
                );
            }
            return self.compile_array_shift(builder, &args[0]);
        }
        if name == "__rt_string_concat" {
            if args.len() != 2 {
                panic!(
                    "Compile error: '__rt_string_concat' expects 2 arguments, got {}",
                    args.len()
                );
            }
            return self.compile_string_concat(builder, &args[0], &args[1]);
        }
        if name == "__rt_string_slice" {
            if args.len() != 3 {
                panic!(
                    "Compile error: '__rt_string_slice' expects 3 arguments, got {}",
                    args.len()
                );
            }
            return self.compile_string_slice(builder, &args[0], &args[1], &args[2]);
        }
        if name == "__rt_string_char_code_at" {
            if args.len() != 2 {
                panic!(
                    "Compile error: '__rt_string_char_code_at' expects 2 arguments, got {}",
                    args.len()
                );
            }
            return self.compile_string_char_code_at(builder, &args[0], &args[1]);
        }
        if name == "__rt_string_from_char_code" {
            if args.len() != 1 {
                panic!(
                    "Compile error: '__rt_string_from_char_code' expects 1 argument, got {}",
                    args.len()
                );
            }
            return self.compile_string_from_char_code(builder, &args[0]);
        }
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
