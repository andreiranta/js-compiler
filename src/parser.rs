use oxc_allocator::Allocator;
use oxc_ast::ast::{Expression, Statement};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::ast::{Expr, Stmt};

pub fn parse(source: &str) -> Vec<Stmt> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();

    if !parsed.diagnostics.is_empty() {
        panic!("Syntax errors: {:?}", parsed.diagnostics);
    }

    parsed.program.body.iter().map(deal_width_stmt).collect()
}

fn deal_width_stmt(stmt: &Statement) -> Stmt {
    match stmt {
        Statement::ExpressionStatement(expr_stmt) => {
            Stmt::Expr(deal_width_expr(&expr_stmt.expression))
        }
        other => panic!("Unsupported statement: {:?}", other),
    }
}

fn deal_width_expr(expr: &Expression) -> Expr {
    match expr {
        Expression::StringLiteral(lit) => {
            let text = lit.value.as_str().unwrap().to_string();
            Expr::Str(text)
        }
        Expression::CallExpression(call) => {
            if let Expression::StaticMemberExpression(member) = &call.callee {
                if let Expression::Identifier(obj) = &member.object {
                    if obj.name == "console" && member.property.name == "log" {
                        let arg = call.arguments[0]
                            .as_expression()
                            .expect("console.log requires an argument");
                        return Expr::ConsoleLog(Box::new(deal_width_expr(arg)));
                    }
                }
            }
            panic!("Unsupported function call");
        }
        other => panic!("Unsupported expression: {:?}", other),
    }
}