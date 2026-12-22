use oxc_ast::ast::{
    Expression, NumericLiteral, SimpleAssignmentTarget, UnaryExpression, UpdateExpression,
    UpdateOperator,
};

use ast::{BinOp, Expr, UpdateOp};

use super::{IdGen, expr::deal_with_expr};

pub(super) fn numeric_literal(lit: &NumericLiteral) -> Expr {
    number_expr(lit.value)
}

fn number_expr(val: f64) -> Expr {
    let is_neg_zero = val == 0.0 && val.is_sign_negative();
    if !is_neg_zero && val.fract() == 0.0 && val >= i32::MIN as f64 && val <= i32::MAX as f64 {
        Expr::Int(val as i32)
    } else {
        Expr::Float(val)
    }
}

pub(super) fn unary_negation(unary: &UnaryExpression, ids: &mut IdGen) -> Expr {
    if let Expression::NumericLiteral(lit) = &unary.argument {
        return number_expr(-lit.value);
    }

    Expr::Binary {
        left: Box::new(Expr::Int(0)),
        op: BinOp::Sub,
        right: Box::new(deal_with_expr(&unary.argument, ids)),
    }
}

pub(super) fn update_expression(update: &UpdateExpression) -> Expr {
    let SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) = &update.argument else {
        panic!("Only simple variable targets are supported for ++/--");
    };
    let op = match update.operator {
        UpdateOperator::Increment => UpdateOp::Inc,
        UpdateOperator::Decrement => UpdateOp::Dec,
    };
    Expr::Update {
        name: ident.name.to_string(),
        op,
        prefix: update.prefix,
    }
}
