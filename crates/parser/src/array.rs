use oxc_ast::ast::{
    Argument, ArrayExpression, ComputedMemberExpression, Expression, NewExpression,
    StaticMemberExpression,
};

use ast::Expr;

use super::{IdGen, console, expr::deal_with_expr};

pub(super) fn array_expression(arr: &ArrayExpression, ids: &mut IdGen) -> Expr {
    let elements = arr
        .elements
        .iter()
        .map(|elem| {
            let expr = elem.as_expression().expect(
                "Sparse holes and spread elements are not supported in array literals",
            );
            deal_with_expr(expr, ids)
        })
        .collect();
    Expr::ArrayLit {
        site: ids.array_site(),
        elements,
    }
}

pub(super) fn new_expression(new_expr: &NewExpression, ids: &mut IdGen) -> Expr {
    if let Expression::Identifier(ident) = &new_expr.callee {
        if ident.name == "Array" {
            if new_expr.arguments.len() != 1 {
                panic!("Only new Array(length) with a single argument is supported");
            }
            let len_expr = new_expr.arguments[0]
                .as_expression()
                .expect("Spread arguments are not supported in new Array()");
            return Expr::NewArray {
                site: ids.array_site(),
                length: Box::new(deal_with_expr(len_expr, ids)),
            };
        }
    }
    panic!("Unsupported new expression");
}

pub(super) fn computed_member(member: &ComputedMemberExpression, ids: &mut IdGen) -> Expr {
    Expr::Index {
        object: Box::new(deal_with_expr(&member.object, ids)),
        index: Box::new(deal_with_expr(&member.expression, ids)),
    }
}

pub(super) fn static_member(member: &StaticMemberExpression, ids: &mut IdGen) -> Expr {
    Expr::Member {
        object: Box::new(deal_with_expr(&member.object, ids)),
        prop: member.property.name.to_string(),
    }
}

pub(super) fn index_assignment(
    member: &ComputedMemberExpression,
    value: &Expression,
    ids: &mut IdGen,
) -> Expr {
    Expr::IndexAssign {
        object: Box::new(deal_with_expr(&member.object, ids)),
        index: Box::new(deal_with_expr(&member.expression, ids)),
        value: Box::new(deal_with_expr(value, ids)),
    }
}

pub(super) fn method_call(
    member: &StaticMemberExpression,
    args: &[Argument<'_>],
    ids: &mut IdGen,
) -> Expr {
    if let Some(expr) = console::console_log(member, args, ids) {
        return expr;
    }
    return Expr::MethodCall {
        object: Box::new(deal_with_expr(&member.object, ids)),
        method: member.property.name.to_string(),
        args: super::deal_with_call_args(args, "method calls", ids),
    };
}
