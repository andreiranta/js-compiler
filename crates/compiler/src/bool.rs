use cranelift_codegen::ir::{InstBuilder, Value, types};
use cranelift_frontend::FunctionBuilder;

use ast::{Expr, LogicalOp};

use super::Codegen;
use super::expr::Val;
use super::number::emit_f64_truthy;
use super::runtime::TAG_BOOL;

impl Codegen {
    pub(super) fn tag_bool(&self, builder: &mut FunctionBuilder, b: Value) -> Value {
        let extended = builder.ins().uextend(types::I64, b);
        let shifted = builder.ins().ishl_imm_s(extended, 32);
        builder.ins().bor_imm_s(shifted, TAG_BOOL)
    }

    pub(super) fn compile_bool(&mut self, builder: &mut FunctionBuilder, b: bool) -> Val {
        let raw = builder.ins().iconst(types::I8, b as i64);
        Val::Dyn(self.tag_bool(builder, raw))
    }

    pub(super) fn compile_not(&mut self, builder: &mut FunctionBuilder, inner: &Expr) -> Val {
        let truthy = self.compile_cond(builder, inner);
        let inverted = builder.ins().bxor_imm_s(truthy, 1);
        Val::Dyn(self.tag_bool(builder, inverted))
    }

    pub(super) fn compile_logical(
        &mut self,
        builder: &mut FunctionBuilder,
        left: &Expr,
        op: &LogicalOp,
        right: &Expr,
    ) -> Val {
        let lhs = self.compile_expr(builder, left);
        let (lhs_val, truthy) = match lhs {
            Val::F64(f) => {
                let t = emit_f64_truthy(builder, f);
                let tagged = self.val_to_dyn(builder, lhs);
                (tagged, t)
            }
            Val::ArrF64(v) | Val::ArrDyn(v) => (v, builder.ins().iconst(types::I8, 1)),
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
}
