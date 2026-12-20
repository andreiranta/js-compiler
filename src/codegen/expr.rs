use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{InstBuilder, MemFlagsData, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{DataDescription, Module};

use crate::analysis::VarKind;
use crate::ast::{BinOp, Expr, LogicalOp, UpdateOp};

use super::Codegen;
use super::runtime::{ARR_DATA_OFFSET, ARR_LEN_OFFSET, OBJ_STRING};

#[derive(Clone, Copy)]
pub(super) enum Val {
    F64(Value),
    ArrF64(Value),
    ArrDyn(Value),
    Dyn(Value),
}

#[derive(Clone, Copy)]
struct ExprVal {
    val: Val,
    owned: bool,
}

impl ExprVal {
    fn owned(val: Val) -> Self {
        Self { val, owned: true }
    }

    fn borrowed(val: Val) -> Self {
        Self { val, owned: false }
    }
}

// Conservative check: can evaluating `expr` reassign the local binding `target`?
// NOTE: Functions currently cannot capture outer/local variables; once closures
// or captured mutable bindings exist, `Call` and `MethodCall` must return `true`
// (or inspect capture sets).
fn expr_mutates_var(expr: &Expr, target: &str) -> bool {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Str(_) | Expr::Ident(_) => false,
        Expr::Not(inner) => expr_mutates_var(inner, target),
        Expr::Assign { name, value } => name == target || expr_mutates_var(value, target),
        Expr::Update { name, .. } => name == target,
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_mutates_var(left, target) || expr_mutates_var(right, target)
        }
        Expr::ConsoleLog(args) | Expr::Call { args, .. } => {
            args.iter().any(|arg| expr_mutates_var(arg, target))
        }
        Expr::ArrayLit { elements, .. } => {
            elements.iter().any(|elem| expr_mutates_var(elem, target))
        }
        Expr::NewArray { length, .. } => expr_mutates_var(length, target),
        Expr::Index { object, index } => {
            expr_mutates_var(object, target) || expr_mutates_var(index, target)
        }
        Expr::IndexAssign {
            object,
            index,
            value,
        } => {
            expr_mutates_var(object, target)
                || expr_mutates_var(index, target)
                || expr_mutates_var(value, target)
        }
        Expr::Member { object, .. } => expr_mutates_var(object, target),
        Expr::MethodCall { object, args, .. } => {
            expr_mutates_var(object, target)
                || args.iter().any(|arg| expr_mutates_var(arg, target))
        }
    }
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
        raw.extend_from_slice(&u32::MAX.to_ne_bytes());   // 0..4:   refcount
        raw.extend_from_slice(&OBJ_STRING.to_ne_bytes()); // 4..6:   type (u16)
        raw.extend_from_slice(&0u16.to_ne_bytes());       // 6..8:   flags (u16)
        raw.extend_from_slice(&len.to_ne_bytes());        // 8..12:  length (u32)
        raw.extend_from_slice(&0u32.to_ne_bytes());       // 12..16: reserved (u32)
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

    fn compile_maybe_borrowed(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &Expr,
        later: &[Expr],
    ) -> ExprVal {
        if let Expr::Ident(name) = expr {
            if !later.iter().any(|e| expr_mutates_var(e, name)) {
                let (var, kind) = self.resolve_var(name);
                let val = builder.use_var(var);
                return match kind {
                    // `F64` has no RC; mark `owned: true` so boxing via `val_to_dyn`
                    // still releases the temporary `ObjHeapNumber` it allocates.
                    VarKind::F64 => ExprVal::owned(Val::F64(val)),
                    VarKind::ArrF64 => ExprVal::borrowed(Val::ArrF64(val)),
                    VarKind::ArrDyn => ExprVal::borrowed(Val::ArrDyn(val)),
                    VarKind::Dynamic => ExprVal::borrowed(Val::Dyn(val)),
                };
            }
        }
        ExprVal::owned(self.compile_expr(builder, expr))
    }

    fn emit_array_elem_ptr(
        &mut self,
        builder: &mut FunctionBuilder,
        arr_ptr: Value,
        idx_ev: ExprVal,
    ) -> Value {
        let len = builder
            .ins()
            .load(types::I32, MemFlagsData::new(), arr_ptr, ARR_LEN_OFFSET);
        let idx_u32 = match idx_ev.val {
            Val::F64(idx_f64) => {
                // Round-trip via u32 rejects NaN, negatives, fractions, and > UINT32_MAX.
                let truncated = builder.ins().fcvt_to_uint_sat(types::I32, idx_f64);
                let round_trip = builder.ins().fcvt_from_uint(types::F64, truncated);
                let is_exact = builder.ins().fcmp(FloatCC::Equal, idx_f64, round_trip);
                let in_bounds = builder
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, truncated, len);
                let ok = builder.ins().band(is_exact, in_bounds);

                let ok_bb = builder.create_block();
                let err_bb = builder.create_block();
                builder.set_cold_block(err_bb);
                builder.ins().brif(ok, ok_bb, &[], err_bb, &[]);

                builder.seal_block(err_bb);
                builder.switch_to_block(err_bb);
                let err_fn = self
                    .module
                    .declare_func_in_func(self.rt.bounds_error_id, builder.func);
                builder.ins().call(err_fn, &[idx_f64, len]);
                // rt_bounds_error calls exit(1); unreachable fallthrough edge satisfies Cranelift CFG.
                builder.ins().jump(ok_bb, &[]);

                builder.seal_block(ok_bb);
                builder.switch_to_block(ok_bb);
                truncated
            }
            other => {
                let idx_dyn = self.val_to_dyn(builder, other);
                let check_fn = self
                    .module
                    .declare_func_in_func(self.rt.check_index_dyn_id, builder.func);
                let call = builder.ins().call(check_fn, &[idx_dyn, len]);
                let checked = builder.inst_results(call)[0];
                if idx_ev.owned {
                    self.emit_release(builder, idx_dyn);
                }
                checked
            }
        };

        let data_ptr = builder
            .ins()
            .load(types::I64, MemFlagsData::new(), arr_ptr, ARR_DATA_OFFSET);
        let idx_u64 = builder.ins().uextend(types::I64, idx_u32);
        let offset = builder.ins().ishl_imm_s(idx_u64, 3);
        builder.ins().iadd(data_ptr, offset)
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
            Expr::Assign { name, value } => {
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
                            (VarKind::ArrF64, Val::ArrF64(v))
                            | (VarKind::ArrDyn, Val::ArrDyn(v)) => v,
                            _ => unreachable!(
                                "Pre-pass guaranteed matching array assign for '{name}'"
                            ),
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
            // after argument evaluation to avoid boxing F64 args or allocating an args array).
            Expr::ConsoleLog(args) => {
                let mut vals = Vec::with_capacity(args.len());
                for (idx, arg) in args.iter().enumerate() {
                    vals.push(self.compile_maybe_borrowed(builder, arg, &args[idx + 1..]));
                }

                if vals.is_empty() {
                    let callee = self
                        .module
                        .declare_func_in_func(self.rt.print_newline_id, builder.func);
                    builder.ins().call(callee, &[]);
                } else {
                    let last_idx = vals.len() - 1;
                    for (idx, ev) in vals.into_iter().enumerate() {
                        let is_last = idx == last_idx;
                        match ev.val {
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
                            Val::Dyn(v) | Val::ArrF64(v) | Val::ArrDyn(v) => {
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
                                if ev.owned {
                                    self.emit_release(builder, v);
                                }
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
                    Val::ArrF64(v) | Val::ArrDyn(v) => {
                        (v, builder.ins().iconst(types::I8, 1))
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
                    VarKind::ArrF64 | VarKind::ArrDyn => {
                        unreachable!("Analysis widens updated array variables to Dynamic")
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
            Expr::ArrayLit { site, elements } => {
                let kind = self
                    .array_sites
                    .get(site)
                    .copied()
                    .unwrap_or(VarKind::ArrDyn);
                let vals = self.compile_args(builder, elements);
                let len_val = builder.ins().iconst(types::I32, vals.len() as i64);

                match kind {
                    VarKind::ArrF64 => {
                        let new_fn = self
                            .module
                            .declare_func_in_func(self.rt.array_new_f64_id, builder.func);
                        let call = builder.ins().call(new_fn, &[len_val]);
                        let arr_ptr = builder.inst_results(call)[0];
                        if !vals.is_empty() {
                            let data_ptr = builder.ins().load(
                                types::I64,
                                MemFlagsData::new(),
                                arr_ptr,
                                ARR_DATA_OFFSET,
                            );
                            for (idx, val) in vals.into_iter().enumerate() {
                                let raw = match val {
                                    Val::F64(f) => f,
                                    _ => unreachable!("Analysis guaranteed ArrF64 literal elem"),
                                };
                                let off = i32::try_from(idx * 8)
                                    .expect("Array literal offset exceeds i32::MAX");
                                builder.ins().store(MemFlagsData::new(), raw, data_ptr, off);
                            }
                        }
                        Val::ArrF64(arr_ptr)
                    }
                    VarKind::ArrDyn => {
                        // Box elements before loading `data_ptr` so no C call runs while it is live.
                        let mut dyn_vals = Vec::with_capacity(vals.len());
                        for val in vals {
                            dyn_vals.push(self.val_to_dyn(builder, val));
                        }
                        let new_fn = self
                            .module
                            .declare_func_in_func(self.rt.array_new_dyn_id, builder.func);
                        let call = builder.ins().call(new_fn, &[len_val]);
                        let arr_ptr = builder.inst_results(call)[0];
                        if !dyn_vals.is_empty() {
                            let data_ptr = builder.ins().load(
                                types::I64,
                                MemFlagsData::new(),
                                arr_ptr,
                                ARR_DATA_OFFSET,
                            );
                            for (idx, d) in dyn_vals.into_iter().enumerate() {
                                let off = i32::try_from(idx * 8)
                                    .expect("Array literal offset exceeds i32::MAX");
                                builder.ins().store(MemFlagsData::new(), d, data_ptr, off);
                            }
                        }
                        Val::ArrDyn(arr_ptr)
                    }
                    _ => unreachable!("Array literal site must resolve to ArrF64 or ArrDyn"),
                }
            }
            Expr::NewArray { site: _, length } => {
                let len_val = self.compile_expr(builder, length);
                let arr_ptr = match len_val {
                    Val::F64(f) => {
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_new_undef_id, builder.func);
                        let call = builder.ins().call(callee, &[f]);
                        builder.inst_results(call)[0]
                    }
                    other => {
                        let len_dyn = self.val_to_dyn(builder, other);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_new_undef_dyn_id, builder.func);
                        let call = builder.ins().call(callee, &[len_dyn]);
                        let ptr = builder.inst_results(call)[0];
                        self.emit_release(builder, len_dyn);
                        ptr
                    }
                };
                Val::ArrDyn(arr_ptr)
            }
            Expr::Index { object, index } => {
                let obj_ev =
                    self.compile_maybe_borrowed(builder, object, std::slice::from_ref(index));
                let idx_ev = self.compile_maybe_borrowed(builder, index, &[]);
                match obj_ev.val {
                    Val::ArrF64(arr_ptr) => {
                        let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, idx_ev);
                        let elem =
                            builder
                                .ins()
                                .load(types::F64, MemFlagsData::new(), elem_ptr, 0);
                        if obj_ev.owned {
                            self.emit_release(builder, arr_ptr);
                        }
                        Val::F64(elem)
                    }
                    Val::ArrDyn(arr_ptr) => {
                        let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, idx_ev);
                        let elem =
                            builder
                                .ins()
                                .load(types::I64, MemFlagsData::new(), elem_ptr, 0);
                        self.emit_retain(builder, elem);
                        if obj_ev.owned {
                            self.emit_release(builder, arr_ptr);
                        }
                        Val::Dyn(elem)
                    }
                    other => {
                        let obj_dyn = self.val_to_dyn(builder, other);
                        let idx_dyn = self.val_to_dyn(builder, idx_ev.val);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_get_dyn_id, builder.func);
                        let call = builder.ins().call(callee, &[obj_dyn, idx_dyn]);
                        let elem = builder.inst_results(call)[0];
                        if obj_ev.owned {
                            self.emit_release(builder, obj_dyn);
                        }
                        if idx_ev.owned {
                            self.emit_release(builder, idx_dyn);
                        }
                        Val::Dyn(elem)
                    }
                }
            }
            Expr::IndexAssign {
                object,
                index,
                value,
            } => {
                let obj_val = self.compile_expr(builder, object);
                let idx_val = self.compile_expr(builder, index);
                let val = self.compile_expr(builder, value);

                match obj_val {
                    Val::ArrF64(arr_ptr) => {
                        let raw = match val {
                            Val::F64(f) => f,
                            _ => unreachable!("Analysis guaranteed numeric assign into ArrF64"),
                        };
                        let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, ExprVal::owned(idx_val));
                        builder.ins().store(MemFlagsData::new(), raw, elem_ptr, 0);
                        self.emit_release(builder, arr_ptr);
                        Val::F64(raw)
                    }
                    Val::ArrDyn(arr_ptr) => {
                        // Box before storing if `val` is F64 (transfers fresh rc=1 ref to slot while returning F64).
                        let (new_elem, ret_val) = match val {
                            Val::F64(f) => {
                                let boxed = self.val_to_dyn(builder, val);
                                (boxed, Val::F64(f))
                            }
                            Val::ArrF64(v) | Val::ArrDyn(v) | Val::Dyn(v) => {
                                self.emit_retain(builder, v);
                                (v, val)
                            }
                        };
                        let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, ExprVal::owned(idx_val));
                        let old_elem = builder.ins().load(types::I64, MemFlagsData::new(), elem_ptr, 0);
                        builder.ins().store(MemFlagsData::new(), new_elem, elem_ptr, 0);
                        self.emit_release(builder, old_elem);
                        self.emit_release(builder, arr_ptr);
                        ret_val
                    }
                    other => {
                        let obj_dyn = self.val_to_dyn(builder, other);
                        let idx_dyn = self.val_to_dyn(builder, idx_val);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_set_dyn_id, builder.func);
                        match val {
                            Val::F64(f) => {
                                let boxed = self.val_to_dyn(builder, val);
                                builder.ins().call(callee, &[obj_dyn, idx_dyn, boxed]);
                                self.emit_release(builder, boxed);
                                self.emit_release(builder, obj_dyn);
                                self.emit_release(builder, idx_dyn);
                                Val::F64(f)
                            }
                            Val::ArrF64(v) | Val::ArrDyn(v) | Val::Dyn(v) => {
                                // `rt_array_set_dyn` borrows `v`; caller retains ownership for return value.
                                builder.ins().call(callee, &[obj_dyn, idx_dyn, v]);
                                self.emit_release(builder, obj_dyn);
                                self.emit_release(builder, idx_dyn);
                                val
                            }
                        }
                    }
                }
            }
            // TEMPORARY: Only `.length` is supported until objects/builtins land.
            Expr::Member { object, prop } => {
                if prop != "length" {
                    panic!(
                        "Compile error: Unsupported property '{prop}' (only 'length' is supported yet)"
                    );
                }
                let obj_ev = self.compile_maybe_borrowed(builder, object, &[]);
                match obj_ev.val {
                    Val::ArrF64(arr_ptr) | Val::ArrDyn(arr_ptr) => {
                        let len_u32 = builder.ins().load(
                            types::I32,
                            MemFlagsData::new(),
                            arr_ptr,
                            ARR_LEN_OFFSET,
                        );
                        let len_f64 = builder.ins().fcvt_from_uint(types::F64, len_u32);
                        if obj_ev.owned {
                            self.emit_release(builder, arr_ptr);
                        }
                        Val::F64(len_f64)
                    }
                    other => {
                        let obj_dyn = self.val_to_dyn(builder, other);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.get_length_id, builder.func);
                        let call = builder.ins().call(callee, &[obj_dyn]);
                        let len_f64 = builder.inst_results(call)[0];
                        if obj_ev.owned {
                            self.emit_release(builder, obj_dyn);
                        }
                        Val::F64(len_f64)
                    }
                }
            }
            // TEMPORARY: Only `.push(v)` is supported until objects/builtins land.
            Expr::MethodCall {
                object,
                method,
                args,
            } => {
                if method != "push" {
                    panic!(
                        "Compile error: Unsupported method '{method}' (only 'push' is supported yet)"
                    );
                }
                if args.len() != 1 {
                    panic!(
                        "Compile error: Method 'push' expects 1 argument, got {}",
                        args.len()
                    );
                }
                let obj_ev = self.compile_maybe_borrowed(builder, object, args);
                let mut evaluated = self.compile_args(builder, args);
                let item_val = evaluated.pop().unwrap();

                match obj_ev.val {
                    Val::ArrF64(arr_ptr) => {
                        let raw = match item_val {
                            Val::F64(f) => f,
                            _ => unreachable!("Analysis guaranteed numeric push into ArrF64"),
                        };
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_push_f64_id, builder.func);
                        let call = builder.ins().call(callee, &[arr_ptr, raw]);
                        let new_len = builder.inst_results(call)[0];
                        if obj_ev.owned {
                            self.emit_release(builder, arr_ptr);
                        }
                        Val::F64(new_len)
                    }
                    Val::ArrDyn(arr_ptr) => {
                        let item_dyn = self.val_to_dyn(builder, item_val);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_push_dyn_id, builder.func);
                        let call = builder.ins().call(callee, &[arr_ptr, item_dyn]);
                        let new_len = builder.inst_results(call)[0];
                        if obj_ev.owned {
                            self.emit_release(builder, arr_ptr);
                        }
                        Val::F64(new_len)
                    }
                    other => {
                        let obj_dyn = self.val_to_dyn(builder, other);
                        let item_dyn = self.val_to_dyn(builder, item_val);
                        let callee = self
                            .module
                            .declare_func_in_func(self.rt.array_push_dyn_checked_id, builder.func);
                        let call = builder.ins().call(callee, &[obj_dyn, item_dyn]);
                        let new_len = builder.inst_results(call)[0];
                        if obj_ev.owned {
                            self.emit_release(builder, obj_dyn);
                        }
                        Val::F64(new_len)
                    }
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
