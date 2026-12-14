use std::collections::HashMap;
use std::fs;
use std::process::Command;

use cranelift_codegen::ir::{types, AbiParam, InstBuilder, Value};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, DataId, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::ast::{Expr, Stmt};

pub fn compile_to_binary(stmts: &[Stmt], output_path: &str) {
    let mut codegen = Codegen::new();
    codegen.compile_main(stmts);
    codegen.emit_and_link(output_path);
}

struct Codegen {
    module: ObjectModule,
    puts_id: FuncId,
    printf_id: FuncId,
    int_fmt_id: DataId,
    vars: HashMap<String, Variable>
}

impl Codegen {
    fn new() -> Self {
        let mut flags = settings::builder();
        flags.set("use_colocated_libcalls", "false").unwrap();
        flags.set("is_pic", "true").unwrap();

        let isa = cranelift_native::builder()
            .unwrap()
            .finish(settings::Flags::new(flags))
            .unwrap();
        let obj_builder =
            ObjectBuilder::new(isa, "app", cranelift_module::default_libcall_names()).unwrap();
        let mut module = ObjectModule::new(obj_builder);

        let mut puts_sig = module.make_signature();
        puts_sig.params.push(AbiParam::new(types::I64));
        puts_sig.returns.push(AbiParam::new(types::I32));
        let puts_id = module
            .declare_function("puts", Linkage::Import, &puts_sig)
            .unwrap();

        let mut printf_sig = module.make_signature();
        printf_sig.params.push(AbiParam::new(types::I64));
        printf_sig.params.push(AbiParam::new(types::I32));
        printf_sig.returns.push(AbiParam::new(types::I32));
        let printf_id = module
            .declare_function("printf", Linkage::Import, &printf_sig)
            .unwrap();

        let mut fmt_desc = DataDescription::new();
        fmt_desc.define(b"%d\n\0".to_vec().into_boxed_slice());
        let int_fmt_id = module.declare_anonymous_data(false, false).unwrap();
        module.define_data(int_fmt_id, &fmt_desc).unwrap();

        Self {
            module,
            puts_id,
            printf_id,
            int_fmt_id,
            vars: HashMap::new(),
        }
    }

    fn compile_main(&mut self, stmts: &[Stmt]) {
        let mut main_sig = self.module.make_signature();
        main_sig.returns.push(AbiParam::new(types::I32));
        let main_id = self
            .module
            .declare_function("main", Linkage::Export, &main_sig)
            .unwrap();

        let mut ctx = self.module.make_context();
        ctx.func.signature = main_sig;
        let mut builder_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut builder_ctx);

        let block = builder.create_block();
        builder.switch_to_block(block);
        builder.seal_block(block);

        for stmt in stmts {
            self.compile_stmt(&mut builder, stmt);
        }

        let zero = builder.ins().iconst(types::I32, 0);
        builder.ins().return_(&[zero]);

        builder.finalize(self.module.target_config());
        self.module.define_function(main_id, &mut ctx).unwrap();
    }

    fn compile_stmt(&mut self, builder: &mut FunctionBuilder, stmt: &Stmt) {
        match stmt {
            Stmt::Expr(expr) => {
                self.compile_expr(builder, expr);
            },
            Stmt::Let { name, value } => {
                let val = self.compile_expr(builder, value);
                let var = builder.declare_var(types::I64);
                builder.def_var(var, val);
                self.vars.insert(name.clone(), var);
            }
        }
    }

    fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Value {
        match expr {
            Expr::Int(n) => {
                let raw = builder.ins().iconst(types::I32, *n as i64);
                let extended = builder.ins().sextend(types::I64, raw);
                let shifted = builder.ins().ishl_imm_s(extended, 1);
                builder.ins().bor_imm_s(shifted, 1)
            }
            Expr::Str(text) => {
                let mut data_desc = DataDescription::new();
                let c_string = format!("{text}\0");
                data_desc.define(c_string.into_bytes().into_boxed_slice());

                let data_id = self.module.declare_anonymous_data(false, false).unwrap();
                self.module.define_data(data_id, &data_desc).unwrap();

                let local_data = self.module.declare_data_in_func(data_id, builder.func);
                builder.ins().symbol_value(types::I64, local_data)
            }
            Expr::Ident(name) => {
                let var = *self
                    .vars
                    .get(name)
                    .unwrap_or_else(|| panic!("Undefined variable: {name}"));
                builder.use_var(var)
            }
            Expr::ConsoleLog(arg) => {
                let val = self.compile_expr(builder, arg);

                let tag = builder.ins().band_imm_s(val, 1);

                let int_block = builder.create_block();
                let str_block = builder.create_block();
                let merge_block = builder.create_block();

                builder.ins().brif(tag, int_block, &[], str_block, &[]);

                // Bit 0 == 1 -> untag (val >> 1) and call printf("%d\n", num)
                builder.switch_to_block(int_block);
                builder.seal_block(int_block);
                let shifted = builder.ins().sshr_imm_s(val, 1);
                let num = builder.ins().ireduce(types::I32, shifted);
                let fmt_data = self
                    .module
                    .declare_data_in_func(self.int_fmt_id, builder.func);
                let fmt_ptr = builder.ins().symbol_value(types::I64, fmt_data);
                let printf_callee = self
                    .module
                    .declare_func_in_func(self.printf_id, builder.func);
                builder.ins().call(printf_callee, &[fmt_ptr, num]);
                builder.ins().jump(merge_block, &[]);

                // Bit 0 == 0 -> call puts(val)
                builder.switch_to_block(str_block);
                builder.seal_block(str_block);
                let puts_callee = self.module.declare_func_in_func(self.puts_id, builder.func);
                builder.ins().call(puts_callee, &[val]);
                builder.ins().jump(merge_block, &[]);

                builder.switch_to_block(merge_block);
                builder.seal_block(merge_block);

                builder.ins().iconst(types::I64, 0)
            }
        }
    }

    fn emit_and_link(self, output_path: &str) {
        let obj_bytes = self.module.finish().emit().unwrap();
        fs::write("output.o", obj_bytes).unwrap();

        let status = Command::new("cc")
            .args(["output.o", "-o", output_path])
            .status()
            .unwrap();
        assert!(status.success());
    }
}