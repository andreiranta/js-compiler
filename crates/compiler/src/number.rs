use cranelift_codegen::ir::condcodes::FloatCC;
use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;
use cranelift_module::Module;

use analysis::VarKind;
use ast::{BinOp, Expr, UpdateOp};

use super::Codegen;
use super::expr::Val;

pub(super) fn emit_f64_cmp(
    builder: &mut FunctionBuilder,
    op: BinOp,
    lhs: Value,
    rhs: Value,
) -> Value {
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

pub(super) fn emit_f64_truthy(builder: &mut FunctionBuilder, f: Value) -> Value {
    // JS truthiness for numbers: false on +0.0, -0.0, and NaN
    let zero = builder.ins().f64const(0.0);
    let is_not_nan = builder.ins().fcmp(FloatCC::Equal, f, f);
    let is_ne_zero = builder.ins().fcmp(FloatCC::NotEqual, f, zero);
    builder.ins().band(is_not_nan, is_ne_zero)
}

impl Codegen {
    pub(super) fn compile_binary(
        &mut self,
        builder: &mut FunctionBuilder,
        left: &Expr,
        op: &BinOp,
        right: &Expr,
    ) -> Val {
        let lhs = self.compile_expr(builder, left);
        let rhs = self.compile_expr(builder, right);

        if let (Val::F64(l), Val::F64(r)) = (lhs, rhs) {
            return match op {
                BinOp::Add => Val::F64(builder.ins().fadd(l, r)),
                BinOp::Sub => Val::F64(builder.ins().fsub(l, r)),
                BinOp::Mul => Val::F64(builder.ins().fmul(l, r)),
                BinOp::Div => Val::F64(builder.ins().fdiv(l, r)),
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => {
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
                    BinOp::Add => self.rt.add_num_id,
                    BinOp::Sub => self.rt.sub_num_id,
                    BinOp::Mul => self.rt.mul_num_id,
                    BinOp::Div => self.rt.div_num_id,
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

    pub(super) fn compile_update(
        &mut self,
        builder: &mut FunctionBuilder,
        name: &str,
        op: &UpdateOp,
        prefix: &bool,
    ) -> Val {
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
                    UpdateOp::Inc => self.rt.add_num_id,
                    UpdateOp::Dec => self.rt.sub_num_id,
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
            VarKind::ArrF64 | VarKind::ArrDyn => {
                unreachable!("Analysis widens updated array variables to Dynamic")
            }
        }
    }
}
