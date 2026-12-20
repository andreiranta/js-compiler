use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, AssignmentOperator, AssignmentTarget, BinaryOperator, BindingPattern, Expression,
    ForStatementInit, LogicalOperator, SimpleAssignmentTarget, Statement, UnaryOperator,
    UpdateOperator, VariableDeclaration,
};
use oxc_parser::Parser;
use oxc_span::SourceType;

use crate::ast::{ArraySiteId, BinOp, BindingId, Expr, LogicalOp, Param, Stmt, UpdateOp};

struct IdGen {
    next_binding: usize,
    next_array_site: usize,
}

impl IdGen {
    fn new() -> Self {
        Self {
            next_binding: 0,
            next_array_site: 0,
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
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();

    if !parsed.diagnostics.is_empty() {
        panic!("Syntax errors: {:?}", parsed.diagnostics);
    }

    let mut ids = IdGen::new();
    parsed
        .program
        .body
        .iter()
        .map(|stmt| deal_with_stmt(stmt, &mut ids))
        .collect()
}

fn deal_with_stmt(stmt: &Statement, ids: &mut IdGen) -> Stmt {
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
    let init = declarator
        .init
        .as_ref()
        .expect("Variables must have an initial value");

    Stmt::Let {
        id: ids.binding(),
        name: ident.name.to_string(),
        value: deal_with_expr(init, ids),
    }
}

fn number_expr(val: f64) -> Expr {
    let is_neg_zero = val == 0.0 && val.is_sign_negative();
    if !is_neg_zero && val.fract() == 0.0 && val >= i32::MIN as f64 && val <= i32::MAX as f64 {
        Expr::Int(val as i32)
    } else {
        Expr::Float(val)
    }
}

fn deal_with_call_args(args: &[Argument<'_>], context: &str, ids: &mut IdGen) -> Vec<Expr> {
    args.iter()
        .map(|arg| {
            let expr = arg
                .as_expression()
                .unwrap_or_else(|| panic!("Spread arguments are not supported in {context} yet"));
            deal_with_expr(expr, ids)
        })
        .collect()
}

fn deal_with_expr(expr: &Expression, ids: &mut IdGen) -> Expr {
    match expr {
        Expression::NumericLiteral(lit) => number_expr(lit.value),
        Expression::BooleanLiteral(lit) => Expr::Bool(lit.value),
        Expression::UnaryExpression(unary) => match unary.operator {
            UnaryOperator::UnaryNegation => {
                if let Expression::NumericLiteral(lit) = &unary.argument {
                    return number_expr(-lit.value);
                }

                Expr::Binary {
                    left: Box::new(Expr::Int(0)),
                    op: BinOp::Sub,
                    right: Box::new(deal_with_expr(&unary.argument, ids)),
                }
            }
            UnaryOperator::LogicalNot => Expr::Not(Box::new(deal_with_expr(&unary.argument, ids))),
            other => panic!("Unsupported unary expression: {:?}", other),
        },
        Expression::ParenthesizedExpression(paren) => deal_with_expr(&paren.expression, ids),
        Expression::ArrayExpression(arr) => {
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
        Expression::NewExpression(new_expr) => {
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
        Expression::ComputedMemberExpression(member) => Expr::Index {
            object: Box::new(deal_with_expr(&member.object, ids)),
            index: Box::new(deal_with_expr(&member.expression, ids)),
        },
        Expression::StaticMemberExpression(member) => Expr::Member {
            object: Box::new(deal_with_expr(&member.object, ids)),
            prop: member.property.name.to_string(),
        },
        Expression::AssignmentExpression(assign) => {
            if assign.operator != AssignmentOperator::Assign {
                panic!("Unsupported assignment operator: {:?}", assign.operator);
            }
            match &assign.left {
                AssignmentTarget::AssignmentTargetIdentifier(ident) => Expr::Assign {
                    name: ident.name.to_string(),
                    value: Box::new(deal_with_expr(&assign.right, ids)),
                },
                AssignmentTarget::ComputedMemberExpression(member) => Expr::IndexAssign {
                    object: Box::new(deal_with_expr(&member.object, ids)),
                    index: Box::new(deal_with_expr(&member.expression, ids)),
                    value: Box::new(deal_with_expr(&assign.right, ids)),
                },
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
        Expression::StringLiteral(lit) => {
            let text = lit.value.as_str().unwrap().to_string();
            Expr::Str(text)
        }
        Expression::Identifier(ident) => Expr::Ident(ident.name.to_string()),
        Expression::CallExpression(call) => {
            if let Expression::StaticMemberExpression(member) = &call.callee {
                // TEMPORARY: Special-cased until `console` is a read-only builtin object and
                // `console.log` resolves like any other function call backed by a builtin implementation.
                if let Expression::Identifier(obj) = &member.object {
                    if obj.name == "console" && member.property.name == "log" {
                        return Expr::ConsoleLog(deal_with_call_args(
                            &call.arguments,
                            "console.log",
                            ids,
                        ));
                    }
                }
                return Expr::MethodCall {
                    object: Box::new(deal_with_expr(&member.object, ids)),
                    method: member.property.name.to_string(),
                    args: deal_with_call_args(&call.arguments, "method calls", ids),
                };
            }
            if let Expression::Identifier(ident) = &call.callee {
                return Expr::Call {
                    name: ident.name.to_string(),
                    args: deal_with_call_args(&call.arguments, "function calls", ids),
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
                left: Box::new(deal_with_expr(&logic.left, ids)),
                op,
                right: Box::new(deal_with_expr(&logic.right, ids)),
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