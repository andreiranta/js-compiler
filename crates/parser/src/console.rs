use oxc_ast::ast::{Argument, Expression, StaticMemberExpression};

use ast::Expr;

use super::IdGen;

pub(super) fn console_log(
    member: &StaticMemberExpression,
    args: &[Argument<'_>],
    ids: &mut IdGen,
) -> Option<Expr> {
    // TEMPORARY: Special-cased until `console` is a read-only builtin object and
    // `console.log` resolves like any other function call backed by a builtin implementation.
    if let Expression::Identifier(obj) = &member.object {
        if obj.name == "console" && member.property.name == "log" {
            return Some(Expr::ConsoleLog(super::deal_with_call_args(
                args,
                "console.log",
                ids,
            )));
        }
    }
    None
}
