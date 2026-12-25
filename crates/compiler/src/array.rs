use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{InstBuilder, MemFlagsData, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;

use analysis::VarKind;
use ast::Expr;

use super::Codegen;
use super::borrow::ExprVal;
use super::expr::Val;
use super::runtime::{ARR_DATA_OFFSET, ARR_LEN_OFFSET};

impl Codegen {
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
                let in_bounds = builder.ins().icmp(IntCC::UnsignedLessThan, truncated, len);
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

        let data_ptr =
            builder
                .ins()
                .load(types::I64, MemFlagsData::new(), arr_ptr, ARR_DATA_OFFSET);
        let idx_u64 = builder.ins().uextend(types::I64, idx_u32);
        let offset = builder.ins().ishl_imm_s(idx_u64, 3);
        builder.ins().iadd(data_ptr, offset)
    }

    pub(super) fn compile_array_lit(
        &mut self,
        builder: &mut FunctionBuilder,
        site: &ast::ArraySiteId,
        elements: &[Expr],
    ) -> Val {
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
                        let off =
                            i32::try_from(idx * 8).expect("Array literal offset exceeds i32::MAX");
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
                        let off =
                            i32::try_from(idx * 8).expect("Array literal offset exceeds i32::MAX");
                        builder.ins().store(MemFlagsData::new(), d, data_ptr, off);
                    }
                }
                Val::ArrDyn(arr_ptr)
            }
            _ => unreachable!("Array literal site must resolve to ArrF64 or ArrDyn"),
        }
    }

    pub(super) fn compile_new_array(
        &mut self,
        builder: &mut FunctionBuilder,
        length: &Expr,
    ) -> Val {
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

    pub(super) fn compile_array_get(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
        index: &Expr,
    ) -> Val {
        let obj_ev = self.compile_maybe_borrowed(builder, object, std::slice::from_ref(index));
        let idx_ev = self.compile_maybe_borrowed(builder, index, &[]);
        match obj_ev.val {
            Val::ArrF64(arr_ptr) => {
                let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, idx_ev);
                let elem = builder
                    .ins()
                    .load(types::F64, MemFlagsData::new(), elem_ptr, 0);
                if obj_ev.owned {
                    self.emit_release(builder, arr_ptr);
                }
                Val::F64(elem)
            }
            Val::ArrDyn(arr_ptr) => {
                let elem_ptr = self.emit_array_elem_ptr(builder, arr_ptr, idx_ev);
                let elem = builder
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

    pub(super) fn compile_array_set(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
        index: &Expr,
        value: &Expr,
    ) -> Val {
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
                let old_elem = builder
                    .ins()
                    .load(types::I64, MemFlagsData::new(), elem_ptr, 0);
                builder
                    .ins()
                    .store(MemFlagsData::new(), new_elem, elem_ptr, 0);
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

    pub(super) fn compile_length(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
    ) -> Val {
        let obj_ev = self.compile_maybe_borrowed(builder, object, &[]);
        match obj_ev.val {
            Val::ArrF64(arr_ptr) | Val::ArrDyn(arr_ptr) => {
                let len_u32 =
                    builder
                        .ins()
                        .load(types::I32, MemFlagsData::new(), arr_ptr, ARR_LEN_OFFSET);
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

    pub(super) fn compile_array_push(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
        args: &[Expr],
    ) -> Val {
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
                self.emit_release(builder, item_dyn);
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
                self.emit_release(builder, item_dyn);
                if obj_ev.owned {
                    self.emit_release(builder, obj_dyn);
                }
                Val::F64(new_len)
            }
        }
    }

    pub(super) fn compile_array_pop(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
    ) -> Val {
        let obj_ev = self.compile_maybe_borrowed(builder, object, &[]);
        let obj_dyn = self.val_to_dyn(builder, obj_ev.val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.array_pop_dyn_id, builder.func);
        let call = builder.ins().call(callee, &[obj_dyn]);
        let res = builder.inst_results(call)[0];
        if obj_ev.owned {
            self.emit_release(builder, obj_dyn);
        }
        Val::Dyn(res)
    }

    pub(super) fn compile_array_shift(
        &mut self,
        builder: &mut FunctionBuilder,
        object: &Expr,
    ) -> Val {
        let obj_ev = self.compile_maybe_borrowed(builder, object, &[]);
        let obj_dyn = self.val_to_dyn(builder, obj_ev.val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.array_shift_dyn_id, builder.func);
        let call = builder.ins().call(callee, &[obj_dyn]);
        let res = builder.inst_results(call)[0];
        if obj_ev.owned {
            self.emit_release(builder, obj_dyn);
        }
        Val::Dyn(res)
    }
}
