use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::{DataDescription, Module};

use super::Codegen;
use super::runtime::OBJ_STRING;

impl Codegen {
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
