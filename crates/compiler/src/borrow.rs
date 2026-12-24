use cranelift_frontend::FunctionBuilder;

use analysis::VarKind;
use ast::Expr;

use super::Codegen;
use super::expr::Val;

#[derive(Clone, Copy)]
pub(super) struct ExprVal {
    pub(super) val: Val,
    pub(super) owned: bool,
}

impl ExprVal {
    pub(super) fn owned(val: Val) -> Self {
        Self { val, owned: true }
    }

    fn borrowed(val: Val) -> Self {
        Self { val, owned: false }
    }
}

// Conservative check: can evaluating `expr` reassign the local binding `target`?
// NOTE: Functions currently cannot capture outer/local variables; once closures
// or captured mutable bindings exist, `Call` and `MethodCall` must return `true`
// (or inspect capture sets).
fn expr_mutates_var(expr: &Expr, target: &str) -> bool {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Bool(_) | Expr::Str(_) | Expr::Ident(_) | Expr::Null => false,
        Expr::Not(inner) => expr_mutates_var(inner, target),
        Expr::Assign { name, value } => name == target || expr_mutates_var(value, target),
        Expr::Update { name, .. } => name == target,
        Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => {
            expr_mutates_var(left, target) || expr_mutates_var(right, target)
        }
        Expr::Call { args, .. } => {
            args.iter().any(|arg| expr_mutates_var(arg, target))
        }
        Expr::ArrayLit { elements, .. } => {
            elements.iter().any(|elem| expr_mutates_var(elem, target))
        }
        Expr::NewArray { length, .. } => expr_mutates_var(length, target),
        Expr::Index { object, index } => {
            expr_mutates_var(object, target) || expr_mutates_var(index, target)
        }
        Expr::IndexAssign {
            object,
            index,
            value,
        } => {
            expr_mutates_var(object, target)
                || expr_mutates_var(index, target)
                || expr_mutates_var(value, target)
        }
        Expr::Member { object, .. } => expr_mutates_var(object, target),
        Expr::MethodCall { object, args, .. } => {
            expr_mutates_var(object, target) || args.iter().any(|arg| expr_mutates_var(arg, target))
        }
    }
}

impl Codegen {
    pub(super) fn compile_maybe_borrowed(
        &mut self,
        builder: &mut FunctionBuilder,
        expr: &Expr,
        later: &[Expr],
    ) -> ExprVal {
        if let Expr::Ident(name) = expr {
            if self.has_var(name) && !later.iter().any(|e| expr_mutates_var(e, name)) {
                let (var, kind) = self.resolve_var(name);
                let val = builder.use_var(var);
                return match kind {
                    // `F64` has no RC; mark `owned: true` so boxing via `val_to_dyn`
                    // still releases the temporary `ObjHeapNumber` it allocates.
                    VarKind::F64 => ExprVal::owned(Val::F64(val)),
                    VarKind::ArrF64 => ExprVal::borrowed(Val::ArrF64(val)),
                    VarKind::ArrDyn => ExprVal::borrowed(Val::ArrDyn(val)),
                    VarKind::Dynamic => ExprVal::borrowed(Val::Dyn(val)),
                };
            }
        }
        ExprVal::owned(self.compile_expr(builder, expr))
    }
}
