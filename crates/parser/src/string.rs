use oxc_ast::ast::StringLiteral;

use ast::Expr;

pub(super) fn string_literal(lit: &StringLiteral) -> Expr {
    let text = lit.value.as_str().unwrap().to_string();
    Expr::Str(text)
}
