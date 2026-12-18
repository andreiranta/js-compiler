use std::collections::HashMap;
use std::fs;
use std::process::Command;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::{AbiParam, Block, FuncRef, InstBuilder, Value, types};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};

use crate::ast::{BinOp, Expr, LogicalOp, Stmt, UpdateOp};

const TAG_I32: i64 = 0x01;
const TAG_BOOL: i64 = 0x03;
const OBJ_STRING: u32 = 2;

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
    scopes: Vec<HashMap<String, Option<Variable>>>,
    loop_stack: Vec<(Block, Block, usize)>,
    block_terminated: bool,
    number_new_id: FuncId,
    add_num_id: FuncId,
    sub_num_id: FuncId,
    mul_num_id: FuncId,
    div_num_id: FuncId,
    cmp_num_id: FuncId,
    strict_eq_id: FuncId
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

        Self {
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

    fn emit_release(&mut self, builder: &mut FunctionBuilder, val: Value) {
        let rt_release = self
            .module
            .declare_func_in_func(self.release_id, builder.func);
        Self::emit_rc_fast(builder, rt_release, val);
    }

    fn release_scopes_down_to(&mut self, builder: &mut FunctionBuilder, target_depth: usize) {
        // Collect first so `self.scopes` isn't borrowed while `emit_release` borrows `self.module`
        let vars_to_release: Vec<Variable> = self.scopes[target_depth..]
            .iter()
            .rev()
            .flat_map(|scope| scope.values().filter_map(|entry| *entry))
            .collect();

        for var in vars_to_release {
            let val = builder.use_var(var);
            self.emit_release(builder, val);
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn exit_scope(&mut self, builder: &mut FunctionBuilder) {
        assert!(self.scopes.len() > 1, "Cannot pop the root scope");
        let scope = self.scopes.pop().unwrap();
        if !self.block_terminated {
            let vars_to_release: Vec<Variable> =
                scope.values().filter_map(|entry| *entry).collect();
            for var in vars_to_release {
                let val = builder.use_var(var);
                self.emit_release(builder, val);
            }
        }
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

    fn initialize_var(&mut self, name: &str, var: Variable) {
        let current_scope = self.scopes.last_mut().expect("No active lexical scope");
        current_scope.insert(name.to_string(), Some(var));
    }

    fn resolve_var(&self, name: &str) -> Variable {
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
                self.emit_release(builder, val);
            },
            Stmt::Let { name, value } => {
                let val = self.compile_expr(builder, value);
                let var = builder.declare_var(types::I64);
                builder.def_var(var, val);
                self.initialize_var(name, var);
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
                let cond_val = self.compile_expr(builder, cond);
                let truthy = self.is_truthy(builder, cond_val);
                self.emit_release(builder, cond_val);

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
                let cond_val = self.compile_expr(builder, cond);
                let truthy = self.is_truthy(builder, cond_val);
                self.emit_release(builder, cond_val);
                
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
                    let cond_val = self.compile_expr(builder, cond_expr);
                    let truthy = self.is_truthy(builder, cond_val);
                    self.emit_release(builder, cond_val);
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
                    self.emit_release(builder, update_val);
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

    fn compile_expr(&mut self, builder: &mut FunctionBuilder, expr: &Expr) -> Value {
        match expr {
            Expr::Int(n) => {
                let raw = builder.ins().iconst(types::I32, *n as i64);
                self.tag_i32(builder, raw)
            }
            Expr::Bool(b) => {
                let raw = builder.ins().iconst(types::I8, *b as i64);
                self.tag_bool(builder, raw)
            }
            Expr::Not(inner) => {
                let val = self.compile_expr(builder, inner);
                let truthy = self.is_truthy(builder, val);
                self.emit_release(builder, val);
                let inverted = builder.ins().bxor_imm_s(truthy, 1);
                self.tag_bool(builder, inverted)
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
                builder.ins().symbol_value(types::I64, local_data)
            }
            Expr::Ident(name) => {
                let var = self.resolve_var(name);
                let val = builder.use_var(var);
                self.emit_retain(builder, val);
                val
            }
            Expr::Float(n) => {
                let raw = builder.ins().f64const(*n);
                let callee = self
                    .module
                    .declare_func_in_func(self.number_new_id, builder.func);
                let call = builder.ins().call(callee, &[raw]);
                builder.inst_results(call)[0]
            }
            Expr::Assign { name, value } => {
                let new_val = self.compile_expr(builder, value);
                let var = self.resolve_var(name);
                let old_val = builder.use_var(var);
                self.emit_retain(builder, new_val);
                self.emit_release(builder, old_val);
                builder.def_var(var, new_val);
                new_val
            }
            Expr::Binary { left, op, right } => {
                let lhs_tagged = self.compile_expr(builder, left);
                let rhs_tagged = self.compile_expr(builder, right);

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
                        let cmp = builder.inst_results(call)[0];
                        self.tag_bool(builder, cmp)
                    }
                    BinOp::Eq | BinOp::Ne => {
                        let callee = self
                            .module
                            .declare_func_in_func(self.strict_eq_id, builder.func);
                        let call = builder.ins().call(callee, &[lhs_tagged, rhs_tagged]);
                        let eq = builder.inst_results(call)[0];
                        let result_bool = match op {
                            BinOp::Eq => eq,
                            BinOp::Ne => builder.ins().bxor_imm_s(eq, 1),
                            _ => unreachable!(),
                        };
                        self.tag_bool(builder, result_bool)
                    }
                };

                self.emit_release(builder, lhs_tagged);
                self.emit_release(builder, rhs_tagged);
                result
            }
            Expr::ConsoleLog(arg) => {
                let val = self.compile_expr(builder, arg);
                let log_callee = self
                    .module
                    .declare_func_in_func(self.console_log_id, builder.func);
                builder.ins().call(log_callee, &[val]);

                self.emit_release(builder, val);

                builder.ins().iconst(types::I64, 0)
            }
            Expr::Logical { left, op, right } => {
                let lhs_val = self.compile_expr(builder, left);
                let truthy = self.is_truthy(builder, lhs_val);

                let rhs_block = builder.create_block();
                let merge_block = builder.create_block();
                builder.append_block_param(merge_block, types::I64);

                match op {
                    LogicalOp::And => {
                        // Truthy lhs -> evaluate rhs; Falsy lhs -> short-circuit with lhs_val
                        builder
                            .ins()
                            .brif(truthy, rhs_block, &[], merge_block, &[lhs_val.into()]);
                    }
                    LogicalOp::Or => {
                        // Truthy lhs -> short-circuit with lhs_val; Falsy lhs -> evaluate rhs
                        builder
                            .ins()
                            .brif(truthy, merge_block, &[lhs_val.into()], rhs_block, &[]);
                    }
                }

                builder.seal_block(rhs_block);
                builder.switch_to_block(rhs_block);
                
                self.emit_release(builder, lhs_val);

                let rhs_val = self.compile_expr(builder, right);
                builder.ins().jump(merge_block, &[rhs_val.into()]);

                builder.seal_block(merge_block);
                builder.switch_to_block(merge_block);
                builder.block_params(merge_block)[0]
            }
            Expr::Update { name, op, prefix } => {
                let var = self.resolve_var(name);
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
                    new_tagged
                } else {
                    old_tagged
                }
            }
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