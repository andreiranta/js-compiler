use cranelift_codegen::ir::{InstBuilder, types};
use cranelift_frontend::FunctionBuilder;

use analysis::VarKind;
use ast::Stmt;

use crate::runtime::TAG_UNDEFINED;

use super::Codegen;
use super::expr::Val;

impl Codegen {
    pub(super) fn compile_stmt(&mut self, builder: &mut FunctionBuilder, stmt: &Stmt) {
        if self.block_terminated {
            return;
        }

        match stmt {
            Stmt::Expr(expr) => {
                let val = self.compile_expr(builder, expr);
                self.emit_release_val(builder, val);
            }
            Stmt::Let { id, name, value } => {
                let kind = self
                    .var_kinds
                    .get(id)
                    .copied()
                    .unwrap_or(VarKind::Dynamic);
                let Some(value) = value else {
                    debug_assert_eq!(
                        kind,
                        VarKind::Dynamic,
                        "Analysis must pin uninitialized '{name}' to Dynamic"
                    );
                    let var = builder.declare_var(types::I64);
                    let undef = builder.ins().iconst(types::I64, TAG_UNDEFINED);
                    builder.def_var(var, undef);
                    self.initialize_var(name, var, VarKind::Dynamic);
                    return;
                };
                let val = self.compile_expr(builder, value);

                match kind {
                    VarKind::F64 => {
                        let raw = match val {
                            Val::F64(v) => v,
                            _ => unreachable!("Pre-pass guaranteed numeric init for '{name}'"),
                        };
                        let var = builder.declare_var(types::F64);
                        builder.def_var(var, raw);
                        self.initialize_var(name, var, VarKind::F64);
                    }
                    VarKind::ArrF64 | VarKind::ArrDyn => {
                        let ptr = match (kind, val) {
                            (VarKind::ArrF64, Val::ArrF64(v))
                            | (VarKind::ArrDyn, Val::ArrDyn(v)) => v,
                            _ => {
                                unreachable!("Pre-pass guaranteed matching array init for '{name}'")
                            }
                        };
                        let var = builder.declare_var(types::I64);
                        builder.def_var(var, ptr);
                        self.initialize_var(name, var, kind);
                    }
                    VarKind::Dynamic => {
                        let tagged = self.val_to_dyn(builder, val);
                        let var = builder.declare_var(types::I64);
                        builder.def_var(var, tagged);
                        self.initialize_var(name, var, VarKind::Dynamic);
                    }
                }
            }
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
                let false_block = else_branch
                    .as_ref()
                    .map(|_| builder.create_block())
                    .unwrap_or(merge_block);
                builder
                    .ins()
                    .brif(truthy, then_block, &[], false_block, &[]);

                builder.seal_block(then_block);
                builder.switch_to_block(then_block);
                self.block_terminated = false;
                self.compile_stmt(builder, then_branch);
                if !self.block_terminated {
                    builder.ins().jump(merge_block, &[]);
                }

                if let Some(else_stmt) = else_branch {
                    builder.seal_block(false_block);
                    builder.switch_to_block(false_block);
                    self.block_terminated = false;
                    self.compile_stmt(builder, else_stmt);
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

                self.loop_stack
                    .push((header_block, exit_block, body_scope_depth));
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
            Stmt::FnDecl { .. } => {
                panic!("Compile error: Nested function declarations are not supported yet");
            }
            Stmt::Return(expr) => {
                let ret_kind = self
                    .current_ret
                    .expect("SyntaxError: Illegal return statement outside of function");
                let ret_val = match (expr, ret_kind) {
                    (Some(e), VarKind::F64) => match self.compile_expr(builder, e) {
                        Val::F64(v) => v,
                        _ => unreachable!("Analysis guaranteed numeric return value"),
                    },
                    (Some(e), VarKind::ArrF64) => match self.compile_expr(builder, e) {
                        Val::ArrF64(v) => v,
                        _ => unreachable!("Analysis guaranteed ArrF64 return value"),
                    },
                    (Some(e), VarKind::ArrDyn) => match self.compile_expr(builder, e) {
                        Val::ArrDyn(v) => v,
                        _ => unreachable!("Analysis guaranteed ArrDyn return value"),
                    },
                    (Some(e), VarKind::Dynamic) => {
                        let val = self.compile_expr(builder, e);
                        self.val_to_dyn(builder, val)
                    }
                    (None, VarKind::Dynamic) => builder.ins().iconst(types::I64, TAG_UNDEFINED),
                    (None, _) => {
                        unreachable!("Analysis cannot infer non-Dynamic return with bare `return;`")
                    }
                };
                self.release_scopes_down_to(builder, 0);
                builder.ins().return_(&[ret_val]);
                self.block_terminated = true;
            }
        }
    }
}
