use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{DataDescription, Module};

use ast::Expr;

use super::Codegen;
use super::expr::Val;
use super::runtime::OBJ_STRING;

impl Codegen {
    fn owned_val_to_f64(&mut self, builder: &mut FunctionBuilder, val: Val) -> Value {
        match val {
            Val::F64(f) => f,
            other => {
                let dyn_val = self.val_to_dyn(builder, other);
                let callee = self
                    .module
                    .declare_func_in_func(self.rt.to_double_id, builder.func);
                let call = builder.ins().call(callee, &[dyn_val]);
                let f = builder.inst_results(call)[0];
                self.emit_release(builder, dyn_val);
                f
            }
        }
    }

    pub(super) fn compile_string_concat(
        &mut self,
        builder: &mut FunctionBuilder,
        a_expr: &Expr,
        b_expr: &Expr,
    ) -> Val {
        let a_val = self.compile_expr(builder, a_expr);
        let b_val = self.compile_expr(builder, b_expr);
        let a_dyn = self.val_to_dyn(builder, a_val);
        let b_dyn = self.val_to_dyn(builder, b_val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.string_concat_id, builder.func);
        let call = builder.ins().call(callee, &[a_dyn, b_dyn]);
        let res = builder.inst_results(call)[0];
        self.emit_release(builder, b_dyn);
        self.emit_release(builder, a_dyn);
        Val::Dyn(res)
    }

    pub(super) fn compile_string_slice(
        &mut self,
        builder: &mut FunctionBuilder,
        str_expr: &Expr,
        start_expr: &Expr,
        end_expr: &Expr,
    ) -> Val {
        let str_val = self.compile_expr(builder, str_expr);
        let start_val = self.compile_expr(builder, start_expr);
        let end_val = self.compile_expr(builder, end_expr);
        let str_dyn = self.val_to_dyn(builder, str_val);
        let start_f64 = self.owned_val_to_f64(builder, start_val);
        let end_f64 = self.owned_val_to_f64(builder, end_val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.string_slice_id, builder.func);
        let call = builder.ins().call(callee, &[str_dyn, start_f64, end_f64]);
        let res = builder.inst_results(call)[0];
        self.emit_release(builder, str_dyn);
        Val::Dyn(res)
    }

    pub(super) fn compile_string_char_code_at(
        &mut self,
        builder: &mut FunctionBuilder,
        str_expr: &Expr,
        idx_expr: &Expr,
    ) -> Val {
        let str_val = self.compile_expr(builder, str_expr);
        let idx_val = self.compile_expr(builder, idx_expr);
        let str_dyn = self.val_to_dyn(builder, str_val);
        let idx_f64 = self.owned_val_to_f64(builder, idx_val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.string_char_code_at_id, builder.func);
        let call = builder.ins().call(callee, &[str_dyn, idx_f64]);
        let res = builder.inst_results(call)[0];
        self.emit_release(builder, str_dyn);
        Val::F64(res)
    }

    pub(super) fn compile_string_from_char_code(
        &mut self,
        builder: &mut FunctionBuilder,
        code_expr: &Expr,
    ) -> Val {
        let code_val = self.compile_expr(builder, code_expr);
        let code_f64 = self.owned_val_to_f64(builder, code_val);
        let callee = self
            .module
            .declare_func_in_func(self.rt.string_from_char_code_id, builder.func);
        let call = builder.ins().call(callee, &[code_f64]);
        let res = builder.inst_results(call)[0];
        Val::Dyn(res)
    }

    pub(super) fn emit_static_string(
        &mut self,
        builder: &mut FunctionBuilder,
        text: &str,
    ) -> Value {
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = u32::try_from(units.len()).expect("String literal exceeds u32::MAX");
        let mut raw = Vec::with_capacity(16 + (units.len() + 1) * 2);
        raw.extend_from_slice(&u32::MAX.to_ne_bytes()); // 0..4:   refcount
        raw.extend_from_slice(&OBJ_STRING.to_ne_bytes()); // 4..6:   type (u16)
        raw.extend_from_slice(&0u16.to_ne_bytes()); // 6..8:   flags (u16)
        raw.extend_from_slice(&len.to_ne_bytes()); // 8..12:  length (u32)
        raw.extend_from_slice(&0u32.to_ne_bytes()); // 12..16: reserved (u32)
        for u in units {
            raw.extend_from_slice(&u.to_ne_bytes());
        }
        raw.extend_from_slice(&0u16.to_ne_bytes());

        let mut data_desc = DataDescription::new();
        data_desc.set_align(8);
        data_desc.define(raw.into_boxed_slice());

        let data_id = self.module.declare_anonymous_data(false, false).unwrap();
        self.module.define_data(data_id, &data_desc).unwrap();

        let local_data = self.module.declare_data_in_func(data_id, builder.func);
        builder.ins().symbol_value(types::I64, local_data)
    }
}
