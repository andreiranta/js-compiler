use oxc_ast::ast::{BooleanLiteral, LogicalExpression, LogicalOperator, UnaryExpression};

use ast::{Expr, LogicalOp};

use super::{IdGen, expr::deal_with_expr};

pub(super) fn boolean_literal(lit: &BooleanLiteral) -> Expr {
    Expr::Bool(lit.value)
}

pub(super) fn logical_not(unary: &UnaryExpression, ids: &mut IdGen) -> Expr {
    Expr::Not(Box::new(deal_with_expr(&unary.argument, ids)))
}

pub(super) fn logical_expression(logic: &LogicalExpression, ids: &mut IdGen) -> Expr {
    let op = match logic.operator {
        LogicalOperator::And => LogicalOp::And,
        LogicalOperator::Or => LogicalOp::Or,
        other => panic!("Unsupported logical operator: {:?}", other),
    };
    Expr::Logical {
        left: Box::new(deal_with_expr(&logic.left, ids)),
        op,
        right: Box::new(deal_with_expr(&logic.right, ids)),
    }
}
