use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use cranelift_codegen::ir::{AbiParam, Block, InstBuilder, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::analysis::{VarKind, collect_var_kinds};
use crate::ast::Stmt;

mod expr;
mod runtime;
mod stmt;

use runtime::RuntimeFuncs;

pub fn compile_to_binary(stmts: &[Stmt], output_path: &str, keep_obj: bool, debug_memory: bool) {
    let mut codegen = Codegen::new();
    codegen.compile_main(stmts);
    codegen.emit_and_link(output_path, keep_obj, debug_memory);
}

struct Codegen {
    module: ObjectModule,
    rt: RuntimeFuncs,
    scopes: Vec<HashMap<String, Option<(Variable, VarKind)>>>,
    var_kinds: HashMap<crate::ast::BindingId, VarKind>,
    loop_stack: Vec<(Block, Block, usize)>,
    block_terminated: bool,
}

impl Codegen {
    fn new() -> Self {
        let mut flags = settings::builder();
        flags.set("use_colocated_libcalls", "false").unwrap();
        flags.set("is_pic", "true").unwrap();
        flags.set("opt_level", "speed").unwrap();

        let isa = cranelift_native::builder()
            .unwrap()
            .finish(settings::Flags::new(flags))
            .unwrap();
        let obj_builder =
            ObjectBuilder::new(isa, "app", cranelift_module::default_libcall_names()).unwrap();
        let mut module = ObjectModule::new(obj_builder);
        let rt = RuntimeFuncs::declare(&mut module);

        Self {
            module,
            rt,
            scopes: vec![HashMap::new()],
            var_kinds: HashMap::new(),
            loop_stack: Vec::new(),
            block_terminated: false,
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn hoist_declarations(&mut self, stmts: &[Stmt]) {
        let current_scope = self.scopes.last_mut().expect("No active lexical scope");
        for stmt in stmts {
            if let Stmt::Let { name, .. } = stmt {
                if current_scope.contains_key(name) {
                    panic!("Compile error: Variable '{name}' is already declared in this scope");
                }
                current_scope.insert(name.clone(), None);
            }
        }
    }

    fn release_scopes_down_to(&mut self, builder: &mut FunctionBuilder, target_depth: usize) {
        let vars_to_release: Vec<Variable> = self.scopes[target_depth..]
            .iter()
            .rev()
            .flat_map(|scope| {
                scope.values().filter_map(|entry| match *entry {
                    Some((var, VarKind::Dynamic)) => Some(var),
                    _ => None,
                })
            })
            .collect();

        for var in vars_to_release {
            let val = builder.use_var(var);
            self.emit_release(builder, val);
        }
    }

    fn exit_scope(&mut self, builder: &mut FunctionBuilder) {
        assert!(self.scopes.len() > 1, "Cannot pop the root scope");
        let target_depth = self.scopes.len() - 1;
        if !self.block_terminated {
            self.release_scopes_down_to(builder, target_depth);
        }
        self.scopes.pop();
    }

    fn initialize_var(&mut self, name: &str, var: Variable, kind: VarKind) {
        let current_scope = self.scopes.last_mut().expect("No active lexical scope");
        current_scope.insert(name.to_string(), Some((var, kind)));
    }

    fn resolve_var(&self, name: &str) -> (Variable, VarKind) {
        for scope in self.scopes.iter().rev() {
            if let Some(entry) = scope.get(name) {
                return entry.unwrap_or_else(|| {
                    panic!("Compile error: Cannot access '{name}' before initialization")
                });
            }
        }
        panic!("Compile error: Undefined variable '{name}'");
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

        self.var_kinds = collect_var_kinds(stmts);
        self.hoist_declarations(stmts);
        for stmt in stmts {
            self.compile_stmt(&mut builder, stmt);
        }

        if !self.block_terminated {
            self.release_scopes_down_to(&mut builder, 0);
        }

        let zero = builder.ins().iconst(types::I32, 0);
        builder.ins().return_(&[zero]);

        builder.finalize(self.module.target_config());
        self.module.define_function(main_id, &mut ctx).unwrap();
    }

    fn emit_and_link(self, output_path: &str, keep_obj: bool, debug_memory: bool) {
        let parent_path = match Path::new(output_path).parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_str().unwrap_or("."),
            _ => ".",
        };
        let obj_bytes = self.module.finish().emit().unwrap();
        let object_path = format!("{parent_path}/output.o");
        fs::write(&object_path, obj_bytes).unwrap();

        let mut command = Command::new("cc");
        if debug_memory {
            command.arg("-g");
            command.arg("-DDEBUG_MEM");
        }
        let status = command
            .arg("-O2")
            .arg(&object_path)
            .args(["runtime/console.c", "runtime/memory.c", "-o"])
            .arg(output_path)
            .status()
            .unwrap();
        assert!(status.success());
        if !keep_obj {
            fs::remove_file(&object_path).unwrap();
        }
    }
}
