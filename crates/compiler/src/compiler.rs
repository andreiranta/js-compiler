use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use cranelift_codegen::ir::{AbiParam, Block, InstBuilder, Signature, Value, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use analysis::{VarKind, analyze_program};
use ast::{ArraySiteId, Param, Stmt};

mod array;
mod bool;
mod borrow;
mod console;
mod expr;
mod number;
mod runtime;
mod stmt;
mod string;

use runtime::RuntimeFuncs;

use crate::runtime::TAG_UNDEFINED;

pub fn compile_to_binary(stmts: &[Stmt], output_path: &str, keep_obj: bool, debug_memory: bool) {
    let mut codegen = Codegen::new();
    codegen.compile_main(stmts);
    codegen.emit_and_link(output_path, keep_obj, debug_memory);
}

struct CompiledFnInfo {
    id: FuncId,
    params: Vec<VarKind>,
    ret: VarKind,
}

fn cranelift_type(kind: VarKind) -> types::Type {
    match kind {
        VarKind::F64 => types::F64,
        VarKind::ArrF64 | VarKind::ArrDyn | VarKind::Dynamic => types::I64,
    }
}

struct Codegen {
    module: ObjectModule,
    rt: RuntimeFuncs,
    scopes: Vec<HashMap<String, Option<(Variable, VarKind)>>>,
    var_kinds: HashMap<ast::BindingId, VarKind>,
    funcs: HashMap<String, CompiledFnInfo>,
    current_ret: Option<VarKind>,
    loop_stack: Vec<(Block, Block, usize)>,
    block_terminated: bool,
    array_sites: HashMap<ArraySiteId, VarKind>,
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
            funcs: HashMap::new(),
            current_ret: None,
            block_terminated: false,
            array_sites: HashMap::new(),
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
                    Some((var, kind)) if kind.is_rc() => Some(var),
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

    fn has_var(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .any(|scope| scope.contains_key(name))
    }

    fn make_fn_sig(&self, params: &[VarKind], ret: VarKind) -> Signature {
        let mut sig = self.module.make_signature();
        for &kind in params {
            sig.params.push(AbiParam::new(cranelift_type(kind)));
        }
        sig.returns.push(AbiParam::new(cranelift_type(ret)));
        sig
    }

    fn compile_function(&mut self, name: &str, params: &[Param], body: &[Stmt]) {
        let (func_id, param_kinds, ret_kind) = {
            let info = self.funcs.get(name).expect("Function must be declared");
            (info.id, info.params.clone(), info.ret)
        };

        let mut ctx = self.module.make_context();
        ctx.func.signature = self.make_fn_sig(&param_kinds, ret_kind);
        let mut builder_ctx = FunctionBuilderContext::new();
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut builder_ctx);

        let entry_block = builder.create_block();
        builder.append_block_params_for_function_params(entry_block);
        builder.switch_to_block(entry_block);
        builder.seal_block(entry_block);

        self.scopes = vec![HashMap::new()];
        self.loop_stack.clear();
        self.block_terminated = false;
        self.current_ret = Some(ret_kind);

        let incoming_params: Vec<Value> = builder.block_params(entry_block).to_vec();
        for ((param, &kind), incoming) in params.iter().zip(&param_kinds).zip(incoming_params) {
            let var = builder.declare_var(cranelift_type(kind));
            builder.def_var(var, incoming);
            self.initialize_var(&param.name, var, kind);
        }

        // Rejects `let` at function root scope if it collides with a parameter name
        self.hoist_declarations(body);
        for stmt in body {
            self.compile_stmt(&mut builder, stmt);
        }

        if !self.block_terminated {
            self.release_scopes_down_to(&mut builder, 0);
            let default_ret = match ret_kind {
                // `Dynamic` can be reached on implicit fallthrough; array arms stay unreachable (0).
                VarKind::F64 => builder.ins().f64const(0.0),
                VarKind::Dynamic => builder.ins().iconst(types::I64, TAG_UNDEFINED),
                VarKind::ArrF64 | VarKind::ArrDyn => builder.ins().iconst(types::I64, 0),
            };
            builder.ins().return_(&[default_ret]);
        }

        builder.finalize(self.module.target_config());
        self.module.define_function(func_id, &mut ctx).unwrap();
    }

    fn compile_main(&mut self, stmts: &[Stmt]) {
        let analysis = analyze_program(stmts);
        self.var_kinds = analysis.var_kinds;
        self.array_sites = analysis.array_sites;

        // 1. Declare all top-level functions up front (forward calls & mutual recursion)
        for stmt in stmts {
            if let Stmt::FnDecl { name, .. } = stmt {
                let sig_info = &analysis.fn_sigs[name];
                let cl_sig = self.make_fn_sig(&sig_info.params, sig_info.ret);
                let symbol = format!("__js_fn_{name}");
                let id = self
                    .module
                    .declare_function(&symbol, Linkage::Local, &cl_sig)
                    .unwrap();
                self.funcs.insert(
                    name.clone(),
                    CompiledFnInfo {
                        id,
                        params: sig_info.params.clone(),
                        ret: sig_info.ret,
                    },
                );
            }
        }

        // 2. Compile each user function body
        for stmt in stmts {
            if let Stmt::FnDecl { name, params, body } = stmt {
                self.compile_function(name, params, body);
            }
        }

        // 3. Compile `main` (skipping function declarations)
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

        self.scopes = vec![HashMap::new()];
        self.loop_stack.clear();
        self.block_terminated = false;
        self.current_ret = None;

        self.hoist_declarations(stmts);
        for stmt in stmts {
            if !matches!(stmt, Stmt::FnDecl { .. }) {
                self.compile_stmt(&mut builder, stmt);
            }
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
        let runtime_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let status = command
            .arg("-O2")
            .arg(&object_path)
            .arg(runtime_dir.join("memory.c"))
            .arg(runtime_dir.join("number.c"))
            .arg(runtime_dir.join("string.c"))
            .arg(runtime_dir.join("array.c"))
            .arg(runtime_dir.join("console.c"))
            .arg("-o")
            .arg(output_path)
            .status()
            .unwrap();
        assert!(status.success());
        if !keep_obj {
            fs::remove_file(&object_path).unwrap();
        }
    }
}
