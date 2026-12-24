use oxc_ast::ast::{BindingPattern, ForStatementInit, Statement, VariableDeclaration};

use ast::{Param, Stmt};

use super::{IdGen, expr::deal_with_expr};

pub(super) fn deal_with_stmt(stmt: &Statement, ids: &mut IdGen) -> Stmt {
    match stmt {
        Statement::FunctionDeclaration(func) => {
            if func.r#async || func.generator {
                panic!("Async and generator functions are not supported yet");
            }
            let name = func
                .id
                .as_ref()
                .expect("Function declaration must have a name")
                .name
                .to_string();
            if func.params.rest.is_some() {
                panic!("Rest parameters are not supported yet");
            }
            let params = func
                .params
                .items
                .iter()
                .map(|param| {
                    let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
                        panic!("Only simple parameter names are supported");
                    };
                    Param {
                        id: ids.binding(),
                        name: ident.name.to_string(),
                    }
                })
                .collect();
            let body = func
                .body
                .as_ref()
                .expect("Function declaration must have a body")
                .statements
                .iter()
                .map(|s| deal_with_stmt(s, ids))
                .collect();
            Stmt::FnDecl { name, params, body }
        }
        Statement::ReturnStatement(ret) => {
            Stmt::Return(ret.argument.as_ref().map(|e| deal_with_expr(e, ids)))
        }
        Statement::ExpressionStatement(expr_stmt) => {
            Stmt::Expr(deal_with_expr(&expr_stmt.expression, ids))
        }
        Statement::VariableDeclaration(decl) => deal_with_vars(decl, ids),
        Statement::BlockStatement(block) => Stmt::Block(
            block
                .body
                .iter()
                .map(|stmt| deal_with_stmt(stmt, ids))
                .collect(),
        ),
        Statement::IfStatement(if_stmt) => Stmt::If {
            cond: deal_with_expr(&if_stmt.test, ids),
            then_branch: Box::new(deal_with_stmt(&if_stmt.consequent, ids)),
            else_branch: if_stmt
                .alternate
                .as_ref()
                .map(|alt| Box::new(deal_with_stmt(alt, ids))),
        },
        Statement::WhileStatement(while_stmt) => Stmt::While {
            cond: deal_with_expr(&while_stmt.test, ids),
            body: Box::new(deal_with_stmt(&while_stmt.body, ids)),
        },
        Statement::ForStatement(for_stmt) => {
            let init = for_stmt.init.as_ref().map(|init| match init {
                ForStatementInit::VariableDeclaration(decl) => Box::new(deal_with_vars(decl, ids)),
                other => {
                    let expr = other
                        .as_expression()
                        .expect("Unsupported for-loop initializer");
                    Box::new(Stmt::Expr(deal_with_expr(expr, ids)))
                }
            });

            Stmt::For {
                init,
                cond: for_stmt.test.as_ref().map(|e| deal_with_expr(e, ids)),
                update: for_stmt.update.as_ref().map(|e| deal_with_expr(e, ids)),
                body: Box::new(deal_with_stmt(&for_stmt.body, ids)),
            }
        }
        Statement::BreakStatement(break_stmt) => {
            if break_stmt.label.is_some() {
                panic!("SyntaxError: Labeled break statements are not supported yet");
            }
            Stmt::Break
        }
        Statement::ContinueStatement(cont_stmt) => {
            if cont_stmt.label.is_some() {
                panic!("SyntaxError: Labeled continue statements are not supported yet");
            }
            Stmt::Continue
        }
        other => panic!("Unsupported statement: {:?}", other),
    }
}

fn deal_with_vars(decl: &VariableDeclaration<'_>, ids: &mut IdGen) -> Stmt {
    if decl.declarations.len() != 1 {
        panic!(
            "Only one variable declarator per declaration is supported, found {}",
            decl.declarations.len()
        );
    }

    let declarator = &decl.declarations[0];
    let BindingPattern::BindingIdentifier(ident) = &declarator.id else {
        panic!("Only simple variable names are supported");
    };
    let value = match &declarator.init {
        Some(init) => Some(deal_with_expr(init, ids)),
        None if decl.kind.is_const() => panic!("Variables must have an initial value"),
        None => None,
    };

    Stmt::Let {
        id: ids.binding(),
        name: ident.name.to_string(),
        value,
    }
}
