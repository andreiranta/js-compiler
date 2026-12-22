use cranelift_codegen::ir::{InstBuilder, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;

use ast::Expr;

use super::Codegen;
use super::expr::Val;

impl Codegen {
    // TEMPORARY: Dedicated lowering until `console.log` resolves as a builtin function
    // intrinsic (which will still lower direct calls straight to rt_print_* / rt_console_log*
    // after argument evaluation to avoid boxing F64 args or allocating an args array).
    pub(super) fn compile_console_log(
        &mut self,
        builder: &mut FunctionBuilder,
        args: &[Expr],
    ) -> Val {
        let mut vals = Vec::with_capacity(args.len());
        for (idx, arg) in args.iter().enumerate() {
            vals.push(self.compile_maybe_borrowed(builder, arg, &args[idx + 1..]));
        }

        if vals.is_empty() {
            let callee = self
                .module
                .declare_func_in_func(self.rt.print_newline_id, builder.func);
            builder.ins().call(callee, &[]);
        } else {
            let last_idx = vals.len() - 1;
            for (idx, ev) in vals.into_iter().enumerate() {
                let is_last = idx == last_idx;
                match ev.val {
                    Val::F64(v) => {
                        if is_last {
                            let callee = self
                                .module
                                .declare_func_in_func(self.rt.print_f64_id, builder.func);
                            builder.ins().call(callee, &[v]);
                        } else {
                            let sep = builder.ins().iconst(types::I32, b' ' as i64);
                            let callee = self
                                .module
                                .declare_func_in_func(self.rt.print_f64_sep_id, builder.func);
                            builder.ins().call(callee, &[v, sep]);
                        }
                    }
                    Val::Dyn(v) | Val::ArrF64(v) | Val::ArrDyn(v) => {
                        if is_last {
                            let callee = self
                                .module
                                .declare_func_in_func(self.rt.console_log_id, builder.func);
                            builder.ins().call(callee, &[v]);
                        } else {
                            let sep = builder.ins().iconst(types::I32, b' ' as i64);
                            let callee = self
                                .module
                                .declare_func_in_func(self.rt.console_log_sep_id, builder.func);
                            builder.ins().call(callee, &[v, sep]);
                        }
                        if ev.owned {
                            self.emit_release(builder, v);
                        }
                    }
                }
            }
        }

        Val::Dyn(builder.ins().iconst(types::I64, 0))
    }
}
