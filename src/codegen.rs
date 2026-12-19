use std::collections::HashMap;
use std::fs;
use std::process::Command;

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{AbiParam, Block, FuncRef, InstBuilder, Value, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::ast::{BinOp, Expr, LogicalOp, Stmt, UpdateOp};

const TAG_I32: i64 = 0x01;
const TAG_BOOL: i64 = 0x03;
const OBJ_STRING: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VarKind {
    F64,
    Dynamic,
}

#[derive(Clone, Copy)]
enum Val {
    F64(Value),
    Dyn(Value),
}

struct VarKindCollector<'a> {
    scopes: Vec<HashMap<&'a str, *const Stmt>>,
    kinds: HashMap<*const Stmt, VarKind>,
    deps: Vec<(*const Stmt, Vec<*const Stmt>)>,
}

impl<'a> VarKindCollector<'a> {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            kinds: HashMap::new(),
            deps: Vec::new(),
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn hoist_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Let { name, .. } = stmt {
            let key = stmt as *const Stmt;
            self.kinds.insert(key, VarKind::F64);
            // Keep first binding on duplicates; `hoist_declarations` still panics on it
            self.scopes
                .last_mut()
                .unwrap()
                .entry(name.as_str())
                .or_insert(key);
        }
    }

    fn hoist_scope(&mut self, stmts: &'a [Stmt]) {
        for stmt in stmts {
            self.hoist_stmt(stmt);
        }
    }

    fn resolve(&self, name: &str) -> Option<*const Stmt> {
        for scope in self.scopes.iter().rev() {
            if let Some(&binding) = scope.get(name) {
                return Some(binding);
            }
        }
        None
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Expr(expr) => {
                let mut ignored = Vec::new();
                self.visit_expr_deps(expr, &mut ignored);
            }
            Stmt::Let { name, value } => {
                let mut deps = Vec::new();
                let is_num = self.visit_expr_deps(value, &mut deps);
                if let Some(&target) = self.scopes.last().unwrap().get(name.as_str()) {
                    if is_num {
                        self.deps.push((target, deps));
                    } else {
                        self.kinds.insert(target, VarKind::Dynamic);
                    }
                }
            }
            Stmt::Block(stmts) => {
                self.enter_scope();
                self.hoist_scope(stmts);
                for inner in stmts {
                    self.visit_stmt(inner);
                }
                self.scopes.pop();
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let mut ignored = Vec::new();
                self.visit_expr_deps(cond, &mut ignored);
                self.visit_stmt(then_branch.as_ref());
                if let Some(else_stmt) = else_branch {
                    self.visit_stmt(else_stmt.as_ref());
                }
            }
            Stmt::While { cond, body } => {
                let mut ignored = Vec::new();
                self.visit_expr_deps(cond, &mut ignored);
                self.visit_stmt(body.as_ref());
            }
            Stmt::For {
                init,
                cond,
                update,
                body,
            } => {
                self.enter_scope();
                if let Some(init_stmt) = init {
                    self.hoist_stmt(init_stmt.as_ref());
                    self.visit_stmt(init_stmt.as_ref());
                }
                if let Some(cond_expr) = cond {
                    let mut ignored = Vec::new();
                    self.visit_expr_deps(cond_expr, &mut ignored);
                }
                if let Some(update_expr) = update {
                    let mut ignored = Vec::new();
                    self.visit_expr_deps(update_expr, &mut ignored);
                }
                self.visit_stmt(body.as_ref());
                self.scopes.pop();
            }
            Stmt::Break | Stmt::Continue => {}
        }
    }

    fn visit_expr_deps(&mut self, expr: &'a Expr, deps: &mut Vec<*const Stmt>) -> bool {
        match expr {
            Expr::Int(_) | Expr::Float(_) => true,
            Expr::Bool(_) | Expr::Str(_) => false,
            Expr::Not(inner) | Expr::ConsoleLog(inner) => {
                let mut ignored = Vec::new();
                self.visit_expr_deps(inner.as_ref(), &mut ignored);
                false
            }
            Expr::Ident(name) => {
                if let Some(target) = self.resolve(name) {
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Assign { name, value } => {
                let mut val_deps = Vec::new();
                let val_is_num = self.visit_expr_deps(value.as_ref(), &mut val_deps);
                if let Some(target) = self.resolve(name) {
                    if val_is_num {
                        self.deps.push((target, val_deps));
                    } else {
                        self.kinds.insert(target, VarKind::Dynamic);
                    }
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Update { name, .. } => {
                if let Some(target) = self.resolve(name) {
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Binary { left, op, right } => match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                    let l_ok = self.visit_expr_deps(left.as_ref(), deps);
                    let r_ok = self.visit_expr_deps(right.as_ref(), deps);
                    l_ok && r_ok
                }
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => {
                    let mut ignored = Vec::new();
                    self.visit_expr_deps(left.as_ref(), &mut ignored);
                    self.visit_expr_deps(right.as_ref(), &mut ignored);
                    false
                }
            },
            Expr::Logical { left, right, .. } => {
                let mut ignored = Vec::new();
                self.visit_expr_deps(left.as_ref(), &mut ignored);
                self.visit_expr_deps(right.as_ref(), &mut ignored);
                false
            }
        }
    }

    fn solve(mut self) -> HashMap<*const Stmt, VarKind> {
        loop {
            let mut changed = false;
            for (target, dep_list) in &self.deps {
                if self.kinds.get(target) == Some(&VarKind::F64)
                    && dep_list
                        .iter()
                        .any(|d| self.kinds.get(d) != Some(&VarKind::F64))
                {
                    self.kinds.insert(*target, VarKind::Dynamic);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.kinds
    }
}

fn collect_var_kinds(stmts: &[Stmt]) -> HashMap<*const Stmt, VarKind> {
    let mut collector = VarKindCollector::new();
    collector.hoist_scope(stmts);
    for stmt in stmts {
        collector.visit_stmt(stmt);
    }
    collector.solve()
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

pub fn compile_to_binary(stmts: &[Stmt], output_path: &str) {
    let mut codegen = Codegen::new();
    codegen.compile_main(stmts);
    codegen.emit_and_link(output_path);
}

struct Codegen {
    module: ObjectModule,
    console_log_id: FuncId,
    retain_id: FuncId,
    release_id: FuncId,
    is_truthy_obj_id: FuncId,
    loop_stack: Vec<(Block, Block, usize)>,
    block_terminated: bool,
    number_new_id: FuncId,
    add_num_id: FuncId,
    sub_num_id: FuncId,
    mul_num_id: FuncId,
    div_num_id: FuncId,
    cmp_num_id: FuncId,
    strict_eq_id: FuncId,
    print_f64_id: FuncId,
    scopes: Vec<HashMap<String, Option<(Variable, VarKind)>>>,
    var_kinds: HashMap<*const Stmt, VarKind>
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

        let mut num_new_sig = module.make_signature();
        num_new_sig.params.push(AbiParam::new(types::F64));
        num_new_sig.returns.push(AbiParam::new(types::I64));
        let number_new_id = module
            .declare_function("rt_number_new", Linkage::Import, &num_new_sig)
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

        Self {
            print_f64_id,
            var_kinds: HashMap::new(),
            module,
            console_log_id,
            retain_id,
            release_id,
            is_truthy_obj_id,
            number_new_id,
            add_num_id,
            sub_num_id,
            mul_num_id,
            div_num_id,
            cmp_num_id,
            scopes: vec![HashMap::new()],
            loop_stack: Vec::new(),
            block_terminated: false,
            strict_eq_id
        }
    }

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

    fn emit_retain(&mut self, builder: &mut FunctionBuilder, val: Value) {
        let rt_retain = self
            .module
            .declare_func_in_func(self.retain_id, builder.func);
        Self::emit_rc_fast(builder, rt_retain, val);
    }

    fn emit_release_val(&mut self, builder: &mut FunctionBuilder, val: Val) {
        if let Val::Dyn(v) = val {
            self.emit_release(builder, v);
        }
    }

    fn val_to_dyn(&mut self, builder: &mut FunctionBuilder, val: Val) -> Value {
        match val {
            Val::Dyn(v) => v,
            Val::F64(v) => {
                let callee = self
                    .module
                    .declare_func_in_func(self.number_new_id, builder.func);
                let call = builder.ins().call(callee, &[v]);
                builder.inst_results(call)[0]
            }
        }
    }

    fn emit_dyn_cmp(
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
                    .declare_func_in_func(self.cmp_num_id, builder.func);
                let call = builder
                    .ins()
                    .call(callee, &[lhs_tagged, rhs_tagged, code_val]);
                builder.inst_results(call)[0]
            }
            BinOp::Eq | BinOp::Ne => {
                let callee = self
                    .module
                    .declare_func_in_func(self.strict_eq_id, builder.func);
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

    fn emit_release(&mut self, builder: &mut FunctionBuilder, val: Value) {
        let rt_release = self
            .module
            .declare_func_in_func(self.release_id, builder.func);
        Self::emit_rc_fast(builder, rt_release, val);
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
        let scope = self.scopes.pop().unwrap();
        if !self.block_terminated {
            let vars_to_release: Vec<Variable> = scope
                .values()
                .filter_map(|entry| match *entry {
                    Some((var, VarKind::Dynamic)) => Some(var),
                    _ => None,
                })
                .collect();
            for var in vars_to_release {
                let val = builder.use_var(var);
                self.emit_release(builder, val);
            }
        }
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

    fn is_truthy(&mut self, builder: &mut FunctionBuilder, val: Value) -> Value {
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
        let payload = builder.ins().band_imm_s(val, !0xFF);
        let prim_truthy = builder.ins().icmp_imm_s(IntCC::NotEqual, payload, 0);
        builder.ins().jump(merge_block, &[prim_truthy.into()]);

        builder.seal_block(obj_block);
        builder.switch_to_block(obj_block);
        let callee = self
            .module
            .declare_func_in_func(self.is_truthy_obj_id, builder.func);
        let call = builder.ins().call(callee, &[val]);
        let obj_truthy = builder.inst_results(call)[0];
        builder.ins().jump(merge_block, &[obj_truthy.into()]);

        builder.seal_block(merge_block);
        builder.switch_to_block(merge_block);
        builder.block_params(merge_block)[0]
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

    fn compile_stmt(&mut self, builder: &mut FunctionBuilder, stmt: &Stmt) {
        if self.block_terminated { return; }

        match stmt {
            Stmt::Expr(expr) => {
                let val = self.compile_expr(builder, expr);
                self.emit_release_val(builder, val);
            },
            Stmt::Let { name, value } => {
                let kind = self
                    .var_kinds
                    .get(&(stmt as *const Stmt))
                    .copied()
                    .unwrap_or(VarKind::Dynamic);
                let val = self.compile_expr(builder, value);

                match kind {
                    VarKind::F64 => {
                        let raw = match val {
                            Val::F64(v) => v,
                            Val::Dyn(_) => {
                                unreachable!("Pre-pass guaranteed numeric init for '{name}'")
                            }
                        };
                        let var = builder.declare_var(types::F64);
                        builder.def_var(var, raw);
                        self.initialize_var(name, var, VarKind::F64);
                    }
                    VarKind::Dynamic => {
                        let tagged = self.val_to_dyn(builder, val);
                        let var = builder.declare_var(types::I64);
                        builder.def_var(var, tagged);
                        self.initialize_var(name, var, VarKind::Dynamic);
                    }
                }
            },
            Stmt::Block(stmts) => {
                self.enter_scope();
                self.hoist_declarations(stmts);
                for inner in stmts {
                    self.compile_stmt(builder, inner);
                }

                self.exit_scope(builder);
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let truthy = self.compile_cond(builder, cond);

                let then_block = builder.create_block();
                let merge_block = builder.create_block();

                if let Some(else_stmt) = else_branch {
                    let else_block = builder.create_block();
                    builder
                        .ins()
                        .brif(truthy, then_block, &[], else_block, &[]);

                    // Compile `then` branch
                    builder.seal_block(then_block);
                    builder.switch_to_block(then_block);
                    self.block_terminated = false;
                    self.compile_stmt(builder, then_branch);
                    if !self.block_terminated {
                        builder.ins().jump(merge_block, &[]);
                    }

                    // Compile `else` branch
                    builder.seal_block(else_block);
                    builder.switch_to_block(else_block);
                    self.block_terminated = false;
                    self.compile_stmt(builder, else_stmt);
                    if !self.block_terminated {
                        builder.ins().jump(merge_block, &[]);
                    }
                } else {
                    builder
                        .ins()
                        .brif(truthy, then_block, &[], merge_block, &[]);

                    // Compile `then` branch
                    builder.seal_block(then_block);
                    builder.switch_to_block(then_block);
                    self.block_terminated = false;
                    self.compile_stmt(builder, then_branch);
                    if !self.block_terminated {
                        builder.ins().jump(merge_block, &[]);
                    }
                }

                builder.seal_block(merge_block);
                builder.switch_to_block(merge_block);
                self.block_terminated = false;
            }
            Stmt::While { cond, body } => {
                let header_block = builder.create_block();
                let body_block = builder.create_block();
                let exit_block = builder.create_block();

                builder.ins().jump(header_block, &[]);

                // Evaluate loop condition (do not seal header_block until back-edge is emitted)
                builder.switch_to_block(header_block);
                self.block_terminated = false;
                let truthy = self.compile_cond(builder, cond);
                
                builder
                    .ins()
                    .brif(truthy, body_block, &[], exit_block, &[]);

                // Compile loop body
                builder.seal_block(body_block);
                builder.switch_to_block(body_block);
                self.block_terminated = false;
                let body_scope_depth = self.scopes.len();

                self.loop_stack.push((header_block, exit_block, body_scope_depth));
                self.compile_stmt(builder, body);
                self.loop_stack.pop();

                if !self.block_terminated {
                    builder.ins().jump(header_block, &[]);
                }

                // All back-edges and breaks are now in place
                builder.seal_block(header_block);
                builder.seal_block(exit_block);
                builder.switch_to_block(exit_block);
                self.block_terminated = false;
            }
            Stmt::For {
                init,
                cond,
                update,
                body,
            } => {
                // Header `let` declarations live in their own scope wrapping the loop
                self.enter_scope();
                if let Some(init_stmt) = init {
                    self.hoist_declarations(std::slice::from_ref(init_stmt));
                    self.compile_stmt(builder, init_stmt);
                }

                let header_block = builder.create_block();
                let body_block = builder.create_block();
                let update_block = builder.create_block();
                let exit_block = builder.create_block();

                builder.ins().jump(header_block, &[]);

                // Condition check
                builder.switch_to_block(header_block);
                self.block_terminated = false;
                if let Some(cond_expr) = cond {
                    let truthy = self.compile_cond(builder, cond_expr);
                    builder
                        .ins()
                        .brif(truthy, body_block, &[], exit_block, &[]);
                } else {
                    builder.ins().jump(body_block, &[]);
                }

                // Loop body (`continue` targets update_block so the step still runs)
                builder.seal_block(body_block);
                builder.switch_to_block(body_block);
                self.block_terminated = false;

                let body_scope_depth = self.scopes.len();
                self.loop_stack
                    .push((update_block, exit_block, body_scope_depth));

                self.compile_stmt(builder, body);
                self.loop_stack.pop();

                if !self.block_terminated {
                    builder.ins().jump(update_block, &[]);
                }

                // Update step
                builder.seal_block(update_block);
                builder.switch_to_block(update_block);
                self.block_terminated = false;
                if let Some(update_expr) = update {
                    let update_val = self.compile_expr(builder, update_expr);
                    self.emit_release_val(builder, update_val);
                }
                builder.ins().jump(header_block, &[]);

                // Seal header & exit after back-edge and breaks are emitted
                builder.seal_block(header_block);
                builder.seal_block(exit_block);
                builder.switch_to_block(exit_block);
                self.block_terminated = false;
                self.exit_scope(builder);
            }
            Stmt::Break => {
                let &(_, break_target, body_scope_depth) = self
                    .loop_stack
                    .last()
                    .expect("SyntaxError: Illegal break statement outside of loop");
                self.release_scopes_down_to(builder, body_scope_depth);
                builder.ins().jump(break_target, &[]);
                self.block_terminated = true;
            }
            Stmt::Continue => {
                let &(continue_target, _, body_scope_depth) = self
                    .loop_stack
                    .last()
                    .expect("SyntaxError: Illegal continue statement outside of loop");
                self.release_scopes_down_to(builder, body_scope_depth);
                builder.ins().jump(continue_target, &[]);
                self.block_terminated = true;
            }
        }
    }

    fn tag_i32(&self, builder: &mut FunctionBuilder, num: Value) -> Value {
        let extended = builder.ins().uextend(types::I64, num);
        let shifted = builder.ins().ishl_imm_s(extended, 32);
        builder.ins().bor_imm_s(shifted, TAG_I32)
    }

    // fn untag_i32(&self, builder: &mut FunctionBuilder, val: Value) -> Value {
    //     let shifted = builder.ins().ushr_imm_s(val, 32);
    //     builder.ins().ireduce(types::I32, shifted)
    // }

    fn tag_bool(&self, builder: &mut FunctionBuilder, b: Value) -> Value {
        let extended = builder.ins().uextend(types::I64, b);
        let shifted = builder.ins().ishl_imm_s(extended, 32);
        builder.ins().bor_imm_s(shifted, TAG_BOOL)
    }

    // fn untag_bool(&self, builder: &mut FunctionBuilder, val: Value) -> Value {
    //     let shifted = builder.ins().ushr_imm_s(val, 32);
    //     builder.ins().ireduce(types::I8, shifted)
    // }

    fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Val {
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
            Expr::Str(text) => {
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
                Val::Dyn(builder.ins().symbol_value(types::I64, local_data))
            }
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
                            BinOp::Add => self.add_num_id,
                            BinOp::Sub => self.sub_num_id,
                            BinOp::Mul => self.mul_num_id,
                            BinOp::Div => self.div_num_id,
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
            Expr::ConsoleLog(arg) => {
                match self.compile_expr(builder, arg) {
                    Val::F64(v) => {
                        let callee = self
                            .module
                            .declare_func_in_func(self.print_f64_id, builder.func);
                        builder.ins().call(callee, &[v]);
                    }
                    Val::Dyn(val) => {
                        let log_callee = self
                            .module
                            .declare_func_in_func(self.console_log_id, builder.func);
                        builder.ins().call(log_callee, &[val]);
                        self.emit_release(builder, val);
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
                            UpdateOp::Inc => self.add_num_id,
                            UpdateOp::Dec => self.sub_num_id,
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
        }
    }

    fn compile_cond(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Value {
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

    fn emit_and_link(self, output_path: &str) {
        let obj_bytes = self.module.finish().emit().unwrap();
        fs::write("output.o", obj_bytes).unwrap();

        let status = Command::new("cc")
            .args([
                // "-g",
                // "-DDEBUG_MEM",
                "-O2",
                "output.o",
                "runtime/console.c",
                "runtime/memory.c",
                "-o",
                output_path
            ])
            .status()
            .unwrap();
        assert!(status.success());
    }
}