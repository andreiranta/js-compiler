use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{AbiParam, FuncRef, InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{FuncId, Linkage, Module};
use cranelift_object::ObjectModule;

use ast::BinOp;

use super::Codegen;
use super::expr::Val;

// Mirrors runtime/tags.h and runtime/memory.h.
pub(super) const TAG_MASK: i64 = 0xFF;
pub(super) const TAG_I32: i64 = 0x01;
pub(super) const TAG_BOOL: i64 = 0x03;
pub(super) const OBJ_STRING: u16 = 2;
pub(super) const ARR_LEN_OFFSET: i32 = 8;
pub(super) const ARR_DATA_OFFSET: i32 = 24;
pub(super) const TAG_UNDEFINED: i64 = 0x05;
pub(super) const TAG_NULL: i64 = 0x07;

pub(super) struct RuntimeFuncs {
    pub(super) console_log_id: FuncId,
    pub(super) print_f64_id: FuncId,
    pub(super) retain_id: FuncId,
    pub(super) release_id: FuncId,
    pub(super) is_truthy_obj_id: FuncId,
    pub(super) box_number_id: FuncId,
    pub(super) to_double_id: FuncId,
    pub(super) add_num_id: FuncId,
    pub(super) sub_num_id: FuncId,
    pub(super) mul_num_id: FuncId,
    pub(super) div_num_id: FuncId,
    pub(super) cmp_num_id: FuncId,
    pub(super) strict_eq_id: FuncId,
    // C helpers backing `console.log` (kept as the intrinsic target after builtin objects land).
    pub(super) console_log_sep_id: FuncId,
    pub(super) print_f64_sep_id: FuncId,
    pub(super) print_newline_id: FuncId,
    pub(super) array_new_f64_id: FuncId,
    pub(super) array_new_dyn_id: FuncId,
    pub(super) array_new_undef_id: FuncId,
    pub(super) array_new_undef_dyn_id: FuncId,
    pub(super) array_push_f64_id: FuncId,
    pub(super) array_push_dyn_id: FuncId,
    pub(super) array_push_dyn_checked_id: FuncId,
    pub(super) array_pop_dyn_id: FuncId,
    pub(super) array_shift_dyn_id: FuncId,
    pub(super) get_length_id: FuncId,
    pub(super) array_get_dyn_id: FuncId,
    pub(super) array_set_dyn_id: FuncId,
    pub(super) bounds_error_id: FuncId,
    pub(super) check_index_dyn_id: FuncId,
    pub(super) string_concat_id: FuncId,
    pub(super) string_slice_id: FuncId,
    pub(super) string_char_code_at_id: FuncId,
    pub(super) string_from_char_code_id: FuncId,
}

impl RuntimeFuncs {
    pub(super) fn declare(module: &mut ObjectModule) -> Self {
        let mut log_sig = module.make_signature();
        log_sig.params.push(AbiParam::new(types::I64));
        let console_log_id = module
            .declare_function("rt_console_log", Linkage::Import, &log_sig)
            .unwrap();

        let mut rc_sig = module.make_signature();
        rc_sig.params.push(AbiParam::new(types::I64));
        let retain_id = module
            .declare_function("rt_retain", Linkage::Import, &rc_sig)
            .unwrap();
        let release_id = module
            .declare_function("rt_release", Linkage::Import, &rc_sig)
            .unwrap();

        let mut truthy_sig = module.make_signature();
        truthy_sig.params.push(AbiParam::new(types::I64));
        truthy_sig.returns.push(AbiParam::new(types::I8));
        let is_truthy_obj_id = module
            .declare_function("rt_is_truthy_obj", Linkage::Import, &truthy_sig)
            .unwrap();

        let mut box_number_sig = module.make_signature();
        box_number_sig.params.push(AbiParam::new(types::F64));
        box_number_sig.returns.push(AbiParam::new(types::I64));
        let box_number_id = module
            .declare_function("rt_box_number", Linkage::Import, &box_number_sig)
            .unwrap();

        let mut to_double_sig = module.make_signature();
        to_double_sig.params.push(AbiParam::new(types::I64));
        to_double_sig.returns.push(AbiParam::new(types::F64));
        let to_double_id = module
            .declare_function("rt_to_double", Linkage::Import, &to_double_sig)
            .unwrap();

        let mut bin_num_sig = module.make_signature();
        bin_num_sig.params.push(AbiParam::new(types::I64));
        bin_num_sig.params.push(AbiParam::new(types::I64));
        bin_num_sig.returns.push(AbiParam::new(types::I64));

        let add_num_id = module
            .declare_function("rt_add_num", Linkage::Import, &bin_num_sig)
            .unwrap();
        let sub_num_id = module
            .declare_function("rt_sub_num", Linkage::Import, &bin_num_sig)
            .unwrap();
        let mul_num_id = module
            .declare_function("rt_mul_num", Linkage::Import, &bin_num_sig)
            .unwrap();
        let div_num_id = module
            .declare_function("rt_div_num", Linkage::Import, &bin_num_sig)
            .unwrap();

        let mut cmp_num_sig = module.make_signature();
        cmp_num_sig.params.push(AbiParam::new(types::I64));
        cmp_num_sig.params.push(AbiParam::new(types::I64));
        cmp_num_sig.params.push(AbiParam::new(types::I32));
        cmp_num_sig.returns.push(AbiParam::new(types::I8));
        let cmp_num_id = module
            .declare_function("rt_cmp_num", Linkage::Import, &cmp_num_sig)
            .unwrap();

        let mut eq_sig = module.make_signature();
        eq_sig.params.push(AbiParam::new(types::I64));
        eq_sig.params.push(AbiParam::new(types::I64));
        eq_sig.returns.push(AbiParam::new(types::I8));
        let strict_eq_id = module
            .declare_function("rt_strict_eq", Linkage::Import, &eq_sig)
            .unwrap();

        let mut print_f64_sig = module.make_signature();
        print_f64_sig.params.push(AbiParam::new(types::F64));
        let print_f64_id = module
            .declare_function("rt_print_f64", Linkage::Import, &print_f64_sig)
            .unwrap();

        let mut log_sep_sig = module.make_signature();
        log_sep_sig.params.push(AbiParam::new(types::I64));
        log_sep_sig.params.push(AbiParam::new(types::I32));
        let console_log_sep_id = module
            .declare_function("rt_console_log_sep", Linkage::Import, &log_sep_sig)
            .unwrap();

        let mut print_f64_sep_sig = module.make_signature();
        print_f64_sep_sig.params.push(AbiParam::new(types::F64));
        print_f64_sep_sig.params.push(AbiParam::new(types::I32));
        let print_f64_sep_id = module
            .declare_function("rt_print_f64_sep", Linkage::Import, &print_f64_sep_sig)
            .unwrap();

        let print_newline_sig = module.make_signature();
        let print_newline_id = module
            .declare_function("rt_print_newline", Linkage::Import, &print_newline_sig)
            .unwrap();

        let mut arr_new_sig = module.make_signature();
        arr_new_sig.params.push(AbiParam::new(types::I32));
        arr_new_sig.returns.push(AbiParam::new(types::I64));
        let array_new_f64_id = module
            .declare_function("rt_array_new_f64", Linkage::Import, &arr_new_sig)
            .unwrap();
        let array_new_dyn_id = module
            .declare_function("rt_array_new_dyn", Linkage::Import, &arr_new_sig)
            .unwrap();

        let mut arr_undef_sig = module.make_signature();
        arr_undef_sig.params.push(AbiParam::new(types::F64));
        arr_undef_sig.returns.push(AbiParam::new(types::I64));
        let array_new_undef_id = module
            .declare_function("rt_array_new_undef", Linkage::Import, &arr_undef_sig)
            .unwrap();

        let mut arr_undef_dyn_sig = module.make_signature();
        arr_undef_dyn_sig.params.push(AbiParam::new(types::I64));
        arr_undef_dyn_sig.returns.push(AbiParam::new(types::I64));
        let array_new_undef_dyn_id = module
            .declare_function("rt_array_new_undef_dyn", Linkage::Import, &arr_undef_dyn_sig)
            .unwrap();

        let mut push_f64_sig = module.make_signature();
        push_f64_sig.params.push(AbiParam::new(types::I64));
        push_f64_sig.params.push(AbiParam::new(types::F64));
        push_f64_sig.returns.push(AbiParam::new(types::F64));
        let array_push_f64_id = module
            .declare_function("rt_array_push_f64", Linkage::Import, &push_f64_sig)
            .unwrap();

        let mut push_dyn_sig = module.make_signature();
        push_dyn_sig.params.push(AbiParam::new(types::I64));
        push_dyn_sig.params.push(AbiParam::new(types::I64));
        push_dyn_sig.returns.push(AbiParam::new(types::F64));
        let array_push_dyn_id = module
            .declare_function("rt_array_push_dyn", Linkage::Import, &push_dyn_sig)
            .unwrap();
        let array_push_dyn_checked_id = module
            .declare_function("rt_array_push_dyn_checked", Linkage::Import, &push_dyn_sig)
            .unwrap();

        let mut pop_dyn_sig = module.make_signature();
        pop_dyn_sig.params.push(AbiParam::new(types::I64));
        pop_dyn_sig.returns.push(AbiParam::new(types::I64));
        let array_pop_dyn_id = module
            .declare_function("rt_array_pop_dyn", Linkage::Import, &pop_dyn_sig)
            .unwrap();

        let mut shift_dyn_sig = module.make_signature();
        shift_dyn_sig.params.push(AbiParam::new(types::I64));
        shift_dyn_sig.returns.push(AbiParam::new(types::I64));
        let array_shift_dyn_id = module
            .declare_function("rt_array_shift_dyn", Linkage::Import, &shift_dyn_sig)
            .unwrap();

        let mut get_len_sig = module.make_signature();
        get_len_sig.params.push(AbiParam::new(types::I64));
        get_len_sig.returns.push(AbiParam::new(types::F64));
        let get_length_id = module
            .declare_function("rt_get_length", Linkage::Import, &get_len_sig)
            .unwrap();

        let mut arr_get_dyn_sig = module.make_signature();
        arr_get_dyn_sig.params.push(AbiParam::new(types::I64));
        arr_get_dyn_sig.params.push(AbiParam::new(types::I64));
        arr_get_dyn_sig.returns.push(AbiParam::new(types::I64));
        let array_get_dyn_id = module
            .declare_function("rt_array_get_dyn", Linkage::Import, &arr_get_dyn_sig)
            .unwrap();

        let mut arr_set_dyn_sig = module.make_signature();
        arr_set_dyn_sig.params.push(AbiParam::new(types::I64));
        arr_set_dyn_sig.params.push(AbiParam::new(types::I64));
        arr_set_dyn_sig.params.push(AbiParam::new(types::I64));
        let array_set_dyn_id = module
            .declare_function("rt_array_set_dyn", Linkage::Import, &arr_set_dyn_sig)
            .unwrap();

        let mut bounds_err_sig = module.make_signature();
        bounds_err_sig.params.push(AbiParam::new(types::F64));
        bounds_err_sig.params.push(AbiParam::new(types::I32));
        let bounds_error_id = module
            .declare_function("rt_bounds_error", Linkage::Import, &bounds_err_sig)
            .unwrap();

        let mut check_idx_dyn_sig = module.make_signature();
        check_idx_dyn_sig.params.push(AbiParam::new(types::I64));
        check_idx_dyn_sig.params.push(AbiParam::new(types::I32));
        check_idx_dyn_sig.returns.push(AbiParam::new(types::I32));
        let check_index_dyn_id = module
            .declare_function("rt_check_index_dyn", Linkage::Import, &check_idx_dyn_sig)
            .unwrap();

        let mut str_concat_sig = module.make_signature();
        str_concat_sig.params.push(AbiParam::new(types::I64));
        str_concat_sig.params.push(AbiParam::new(types::I64));
        str_concat_sig.returns.push(AbiParam::new(types::I64));
        let string_concat_id = module
            .declare_function("rt_string_concat", Linkage::Import, &str_concat_sig)
            .unwrap();

        let mut str_slice_sig = module.make_signature();
        str_slice_sig.params.push(AbiParam::new(types::I64));
        str_slice_sig.params.push(AbiParam::new(types::F64));
        str_slice_sig.params.push(AbiParam::new(types::F64));
        str_slice_sig.returns.push(AbiParam::new(types::I64));
        let string_slice_id = module
            .declare_function("rt_string_slice", Linkage::Import, &str_slice_sig)
            .unwrap();

        let mut str_char_code_sig = module.make_signature();
        str_char_code_sig.params.push(AbiParam::new(types::I64));
        str_char_code_sig.params.push(AbiParam::new(types::F64));
        str_char_code_sig.returns.push(AbiParam::new(types::F64));
        let string_char_code_at_id = module
            .declare_function("rt_string_char_code_at", Linkage::Import, &str_char_code_sig)
            .unwrap();

        let mut str_from_char_code_sig = module.make_signature();
        str_from_char_code_sig.params.push(AbiParam::new(types::F64));
        str_from_char_code_sig.returns.push(AbiParam::new(types::I64));
        let string_from_char_code_id = module
            .declare_function(
                "rt_string_from_char_code",
                Linkage::Import,
                &str_from_char_code_sig,
            )
            .unwrap();

        Self {
            console_log_id,
            print_f64_id,
            retain_id,
            release_id,
            is_truthy_obj_id,
            box_number_id,
            to_double_id,
            add_num_id,
            sub_num_id,
            mul_num_id,
            div_num_id,
            cmp_num_id,
            strict_eq_id,
            console_log_sep_id,
            print_f64_sep_id,
            print_newline_id,
            array_new_f64_id,
            array_new_dyn_id,
            array_new_undef_id,
            array_new_undef_dyn_id,
            array_push_f64_id,
            array_push_dyn_id,
            array_push_dyn_checked_id,
            array_pop_dyn_id,
            array_shift_dyn_id,
            get_length_id,
            array_get_dyn_id,
            array_set_dyn_id,
            bounds_error_id,
            check_index_dyn_id,
            string_concat_id,
            string_slice_id,
            string_char_code_at_id,
            string_from_char_code_id,
        }
    }
}

impl Codegen {
    // we move the check outside the rt_retain/rt_release functions to avoid the c function call overhead for primitives
    fn emit_rc_fast(
        builder: &mut FunctionBuilder,
        rc_func: FuncRef,
        val: Value,
    ) {
        let call_bb = builder.create_block();
        let cont_bb = builder.create_block();
        builder.set_cold_block(call_bb);

        // Skip RC if `val == 0` or low bit is 1 (inline primitive tag).
        let is_zero = builder.ins().icmp_imm_s(IntCC::Equal, val, 0);
        let low_bit = builder.ins().band_imm_s(val, 1);
        let is_prim = builder.ins().icmp_imm_s(IntCC::NotEqual, low_bit, 0);
        let skip = builder.ins().bor(is_zero, is_prim);

        builder.ins().brif(skip, cont_bb, &[], call_bb, &[]);

        builder.seal_block(call_bb);
        builder.switch_to_block(call_bb);
        builder.ins().call(rc_func, &[val]);
        builder.ins().jump(cont_bb, &[]);

        builder.seal_block(cont_bb);
        builder.switch_to_block(cont_bb);
    }

    pub(super) fn emit_retain(&mut self, builder: &mut FunctionBuilder, val: Value) {
        let rt_retain = self
            .module
            .declare_func_in_func(self.rt.retain_id, builder.func);
        Self::emit_rc_fast(builder, rt_retain, val);
    }

    pub(super) fn emit_release_val(&mut self, builder: &mut FunctionBuilder, val: Val) {
        match val {
            Val::F64(_) => {}
            Val::ArrF64(v) | Val::ArrDyn(v) | Val::Dyn(v) => self.emit_release(builder, v),
        }
    }

    pub(super) fn val_to_dyn(&mut self, builder: &mut FunctionBuilder, val: Val) -> Value {
        match val {
            Val::Dyn(v) | Val::ArrF64(v) | Val::ArrDyn(v) => v,
            Val::F64(v) => {
                let callee = self
                    .module
                    .declare_func_in_func(self.rt.box_number_id, builder.func);
                let call = builder.ins().call(callee, &[v]);
                builder.inst_results(call)[0]
            }
        }
    }

    pub(super) fn emit_dyn_cmp(
        &mut self,
        builder: &mut FunctionBuilder,
        op: BinOp,
        lhs_tagged: Value,
        rhs_tagged: Value,
    ) -> Value {
        match op {
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                let code = match op {
                    BinOp::Lt => 0,
                    BinOp::Le => 1,
                    BinOp::Gt => 2,
                    BinOp::Ge => 3,
                    _ => unreachable!(),
                };
                let code_val = builder.ins().iconst(types::I32, code);
                let callee = self
                    .module
                    .declare_func_in_func(self.rt.cmp_num_id, builder.func);
                let call = builder
                    .ins()
                    .call(callee, &[lhs_tagged, rhs_tagged, code_val]);
                builder.inst_results(call)[0]
            }
            BinOp::Eq | BinOp::Ne => {
                let callee = self
                    .module
                    .declare_func_in_func(self.rt.strict_eq_id, builder.func);
                let call = builder.ins().call(callee, &[lhs_tagged, rhs_tagged]);
                let eq = builder.inst_results(call)[0];
                match op {
                    BinOp::Eq => eq,
                    BinOp::Ne => builder.ins().bxor_imm_s(eq, 1),
                    _ => unreachable!(),
                }
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn emit_release(&mut self, builder: &mut FunctionBuilder, val: Value) {
        let rt_release = self
            .module
            .declare_func_in_func(self.rt.release_id, builder.func);
        Self::emit_rc_fast(builder, rt_release, val);
    }

    pub(super) fn is_truthy(&mut self, builder: &mut FunctionBuilder, val: Value) -> Value {
        let is_prim = builder.ins().band_imm_s(val, 1);
        let is_prim_bool = builder.ins().icmp_imm_s(IntCC::NotEqual, is_prim, 0);

        let prim_block = builder.create_block();
        let obj_block = builder.create_block();
        let merge_block = builder.create_block();
        builder.append_block_param(merge_block, types::I8);

        builder
            .ins()
            .brif(is_prim_bool, prim_block, &[], obj_block, &[]);

        builder.seal_block(prim_block);
        builder.switch_to_block(prim_block);
        let payload = builder.ins().band_imm_s(val, !TAG_MASK);
        let prim_truthy = builder.ins().icmp_imm_s(IntCC::NotEqual, payload, 0);
        builder.ins().jump(merge_block, &[prim_truthy.into()]);

        builder.seal_block(obj_block);
        builder.switch_to_block(obj_block);
        let callee = self
            .module
            .declare_func_in_func(self.rt.is_truthy_obj_id, builder.func);
        let call = builder.ins().call(callee, &[val]);
        let obj_truthy = builder.inst_results(call)[0];
        builder.ins().jump(merge_block, &[obj_truthy.into()]);

        builder.seal_block(merge_block);
        builder.switch_to_block(merge_block);
        builder.block_params(merge_block)[0]
    }

    pub(super) fn tag_i32(&self, builder: &mut FunctionBuilder, num: Value) -> Value {
        let extended = builder.ins().uextend(types::I64, num);
        let shifted = builder.ins().ishl_imm_s(extended, 32);
        builder.ins().bor_imm_s(shifted, TAG_I32)
    }
}
