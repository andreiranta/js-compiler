mod array;
mod bool;
mod console;
mod expr;
mod number;
mod stdlib;
mod stmt;
mod string;

use oxc_allocator::Allocator;
use oxc_ast::ast::Argument;
use oxc_parser::Parser;
use oxc_span::SourceType;

use ast::{ArraySiteId, BindingId, Expr, Stmt};

struct IdGen {
    next_binding: usize,
    next_array_site: usize,
    in_method: bool,
}

impl IdGen {
    fn new() -> Self {
        Self {
            next_binding: 0,
            next_array_site: 0,
            in_method: false,
        }
    }

    fn binding(&mut self) -> BindingId {
        let id = BindingId(self.next_binding);
        self.next_binding += 1;
        id
    }

    fn array_site(&mut self) -> ArraySiteId {
        let id = ArraySiteId(self.next_array_site);
        self.next_array_site += 1;
        id
    }
}

pub fn parse(source: &str) -> Vec<Stmt> {
    let mut ids = IdGen::new();
    let mut stmts = stdlib::parse_stdlib(&mut ids);

    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();

    if !parsed.diagnostics.is_empty() {
        panic!("Syntax errors: {:?}", parsed.diagnostics);
    }

    stmts.extend(
        parsed
            .program
            .body
            .iter()
            .map(|stmt| stmt::deal_with_stmt(stmt, &mut ids)),
    );
    stmts
}

fn deal_with_call_args(args: &[Argument<'_>], context: &str, ids: &mut IdGen) -> Vec<Expr> {
    args.iter()
        .map(|arg| {
            let expr = arg
                .as_expression()
                .unwrap_or_else(|| panic!("Spread arguments are not supported in {context} yet"));
            expr::deal_with_expr(expr, ids)
        })
        .collect()
}
