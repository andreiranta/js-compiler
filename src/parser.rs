use oxc_allocator::Allocator;
use oxc_ast::ast::{AssignmentOperator, AssignmentTarget, BinaryOperator, BindingPattern, Expression, ForStatementInit, LogicalOperator, SimpleAssignmentTarget, Statement, UnaryOperator, UpdateOperator, VariableDeclaration};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::ast::{BinOp, BindingId, Expr, LogicalOp, Param, Stmt, UpdateOp};

pub fn parse(source: &str) -> Vec<Stmt> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();

    if !parsed.diagnostics.is_empty() {
        panic!("Syntax errors: {:?}", parsed.diagnostics);
    }

    let mut next_binding_id = 0;
    parsed
        .program
        .body
        .iter()
        .map(|stmt| deal_with_stmt(stmt, &mut next_binding_id))
        .collect()
}

fn deal_with_stmt(stmt: &Statement, next_binding_id: &mut usize) -> Stmt {
    match stmt {
        Statement::ExpressionStatement(expr_stmt) => {
            Stmt::Expr(deal_with_expr(&expr_stmt.expression))
        }
        Statement::VariableDeclaration(decl) => {
            deal_with_vars(decl, next_binding_id)
        }
        Statement::BlockStatement(block) => {
            Stmt::Block(
                block
                    .body
                    .iter()
                    .map(|stmt| deal_with_stmt(stmt, next_binding_id))
                    .collect(),
            )
        }
        Statement::IfStatement(if_stmt) => Stmt::If {
            cond: deal_with_expr(&if_stmt.test),
            then_branch: Box::new(deal_with_stmt(&if_stmt.consequent, next_binding_id)),
            else_branch: if_stmt
                .alternate
                .as_ref()
                .map(|alt| Box::new(deal_with_stmt(alt, next_binding_id))),
        },
        Statement::WhileStatement(while_stmt) => Stmt::While {
            cond: deal_with_expr(&while_stmt.test),
            body: Box::new(deal_with_stmt(&while_stmt.body, next_binding_id)),
        },
        Statement::ForStatement(for_stmt) => {
            let init = for_stmt.init.as_ref().map(|init| match init {
                ForStatementInit::VariableDeclaration(decl) => {
                    Box::new(deal_with_vars(decl, next_binding_id))
                }
                other => {
                    let expr = other
                        .as_expression()
                        .expect("Unsupported for-loop initializer");
                    Box::new(Stmt::Expr(deal_with_expr(expr)))
                }
            });

            Stmt::For {
                init,
                cond: for_stmt.test.as_ref().map(deal_with_expr),
                update: for_stmt.update.as_ref().map(deal_with_expr),
                body: Box::new(deal_with_stmt(&for_stmt.body, next_binding_id)),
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
                    let id = BindingId(*next_binding_id);
                    *next_binding_id += 1;
                    Param {
                        id,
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
                .map(|s| deal_with_stmt(s, next_binding_id))
                .collect();
            Stmt::FnDecl { name, params, body }
        }
        Statement::ReturnStatement(ret) => {
            Stmt::Return(ret.argument.as_ref().map(deal_with_expr))
        }
        other => panic!("Unsupported statement: {:?}", other),
    }
}

fn deal_with_vars(decl: &VariableDeclaration<'_>, next_binding_id: &mut usize) -> Stmt {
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
    let init = declarator
        .init
        .as_ref()
        .expect("Variables must have an initial value");
    let id = BindingId(*next_binding_id);
    *next_binding_id += 1;

    Stmt::Let {
        id,
        name: ident.name.to_string(),
        value: deal_with_expr(init)
    }
}

fn number_expr(val: f64) -> Expr {
    let is_neg_zero = val == 0.0 && val.is_sign_negative();
    if !is_neg_zero
        && val.fract() == 0.0
        && val >= i32::MIN as f64
        && val <= i32::MAX as f64
    {
        Expr::Int(val as i32)
    } else {
        Expr::Float(val)
    }
}

fn deal_with_expr(expr: &Expression) -> Expr {
    match expr {
        Expression::NumericLiteral(lit) => number_expr(lit.value),
        Expression::BooleanLiteral(lit) => Expr::Bool(lit.value),
        Expression::UnaryExpression(unary) => {
            match unary.operator {
                UnaryOperator::UnaryNegation => {
                    if let Expression::NumericLiteral(lit) = &unary.argument {
                        return number_expr(-lit.value);
                    }

                    return Expr::Binary {
                        left: Box::new(Expr::Int(0)),
                        op: BinOp::Sub,
                        right: Box::new(deal_with_expr(&unary.argument)),
                    };
                }
                UnaryOperator::LogicalNot => Expr::Not(Box::new(deal_with_expr(&unary.argument))),
                other => panic!("Unsupported unary expression: {:?}", other),
            }
        }
        Expression::ParenthesizedExpression(paren) => deal_with_expr(&paren.expression),
        Expression::AssignmentExpression(assign) => {
            if assign.operator != AssignmentOperator::Assign {
                panic!("Unsupported assignment operator: {:?}", assign.operator);
            }
            let AssignmentTarget::AssignmentTargetIdentifier(ident) = &assign.left else {
                panic!("Only simple variable assignments are supported");
            };
            Expr::Assign {
                name: ident.name.to_string(),
                value: Box::new(deal_with_expr(&assign.right)),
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
                left: Box::new(deal_with_expr(&bin.left)),
                op,
                right: Box::new(deal_with_expr(&bin.right)),
            }
        }
        Expression::StringLiteral(lit) => {
            let text = lit.value.as_str().unwrap().to_string();
            Expr::Str(text)
        }
        Expression::Identifier(ident) => Expr::Ident(ident.name.to_string()),
        Expression::CallExpression(call) => {
            if let Expression::StaticMemberExpression(member) = &call.callee {
                if let Expression::Identifier(obj) = &member.object {
                    if obj.name == "console" && member.property.name == "log" {
                        if call.arguments.is_empty() {
                            panic!("console.log requires at least one argument");
                        }
                        let arg = call.arguments[0]
                            .as_expression()
                            .expect("console.log requires an argument");
                        return Expr::ConsoleLog(Box::new(deal_with_expr(arg)));
                    }
                }
            }
            if let Expression::Identifier(ident) = &call.callee {
                let args = call
                    .arguments
                    .iter()
                    .map(|arg| {
                        let expr = arg
                            .as_expression()
                            .expect("Spread arguments are not supported yet");
                        deal_with_expr(expr)
                    })
                    .collect();
                return Expr::Call {
                    name: ident.name.to_string(),
                    args,
                };
            }
            panic!("Unsupported function call");
        }
        Expression::LogicalExpression(logic) => {
            let op = match logic.operator {
                LogicalOperator::And => LogicalOp::And,
                LogicalOperator::Or => LogicalOp::Or,
                other => panic!("Unsupported logical operator: {:?}", other),
            };
            Expr::Logical {
                left: Box::new(deal_with_expr(&logic.left)),
                op,
                right: Box::new(deal_with_expr(&logic.right)),
            }
        }
        Expression::UpdateExpression(update) => {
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
        other => panic!("Unsupported expression: {:?}", other),
    }
}