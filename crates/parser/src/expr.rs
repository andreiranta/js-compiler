use oxc_ast::ast::{
    AssignmentOperator, AssignmentTarget, BinaryOperator, Expression, UnaryOperator,
};

use ast::{BinOp, Expr};

use super::{IdGen, array, bool, number, string};

pub(super) fn deal_with_expr(expr: &Expression, ids: &mut IdGen) -> Expr {
    match expr {
        Expression::NumericLiteral(lit) => number::numeric_literal(lit),
        Expression::BooleanLiteral(lit) => bool::boolean_literal(lit),
        Expression::NullLiteral(_) => Expr::Null,
        Expression::UnaryExpression(unary) => match unary.operator {
            UnaryOperator::UnaryNegation => number::unary_negation(unary, ids),
            UnaryOperator::LogicalNot => bool::logical_not(unary, ids),
            other => panic!("Unsupported unary expression: {:?}", other),
        },
        Expression::ParenthesizedExpression(paren) => deal_with_expr(&paren.expression, ids),
        Expression::ArrayExpression(arr) => array::array_expression(arr, ids),
        Expression::NewExpression(new_expr) => array::new_expression(new_expr, ids),
        Expression::ComputedMemberExpression(member) => array::computed_member(member, ids),
        Expression::StaticMemberExpression(member) => array::static_member(member, ids),
        Expression::AssignmentExpression(assign) => {
            if assign.operator != AssignmentOperator::Assign {
                panic!("Unsupported assignment operator: {:?}", assign.operator);
            }
            match &assign.left {
                AssignmentTarget::AssignmentTargetIdentifier(ident) => Expr::Assign {
                    name: ident.name.to_string(),
                    value: Box::new(deal_with_expr(&assign.right, ids)),
                },
                AssignmentTarget::ComputedMemberExpression(member) => {
                    array::index_assignment(member, &assign.right, ids)
                }
                AssignmentTarget::StaticMemberExpression(_) => {
                    panic!("Property assignment is not supported yet");
                }
                other => panic!("Unsupported assignment target: {:?}", other),
            }
        }
        Expression::BinaryExpression(bin) => {
            let op = match bin.operator {
                BinaryOperator::Addition => BinOp::Add,
                BinaryOperator::Subtraction => BinOp::Sub,
                BinaryOperator::Multiplication => BinOp::Mul,
                BinaryOperator::Division => BinOp::Div,
                BinaryOperator::LessThan => BinOp::Lt,
                BinaryOperator::LessEqualThan => BinOp::Le,
                BinaryOperator::GreaterThan => BinOp::Gt,
                BinaryOperator::GreaterEqualThan => BinOp::Ge,
                BinaryOperator::StrictEquality => BinOp::Eq,
                BinaryOperator::StrictInequality => BinOp::Ne,
                other => panic!("Unsupported binary operator: {:?}", other),
            };
            Expr::Binary {
                left: Box::new(deal_with_expr(&bin.left, ids)),
                op,
                right: Box::new(deal_with_expr(&bin.right, ids)),
            }
        }
        Expression::StringLiteral(lit) => string::string_literal(lit),
        Expression::Identifier(ident) => Expr::Ident(ident.name.to_string()),
        Expression::CallExpression(call) => {
            if let Expression::StaticMemberExpression(member) = &call.callee {
                return array::method_call(member, &call.arguments, ids);
            }
            if let Expression::Identifier(ident) = &call.callee {
                return Expr::Call {
                    name: ident.name.to_string(),
                    args: super::deal_with_call_args(&call.arguments, "function calls", ids),
                };
            }
            panic!("Unsupported function call");
        }
        Expression::LogicalExpression(logic) => bool::logical_expression(logic, ids),
        Expression::UpdateExpression(update) => number::update_expression(update),
        Expression::ThisExpression(_) => {
            if !ids.in_method {
                panic!("Compile error: 'this' is only supported inside methods");
            }
            Expr::Ident("__self".to_string())
        },
        other => panic!("Unsupported expression: {:?}", other),
    }
}
