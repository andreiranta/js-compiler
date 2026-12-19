use std::collections::HashMap;

use crate::ast::{BinOp, BindingId, Expr, Stmt};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VarKind {
    F64,
    Dynamic,
}

struct VarKindCollector<'a> {
    scopes: Vec<HashMap<&'a str, BindingId>>,
    kinds: HashMap<BindingId, VarKind>,
    deps: Vec<(BindingId, Vec<BindingId>)>,
}

impl<'a> VarKindCollector<'a> {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            kinds: HashMap::new(),
            deps: Vec::new(),
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn hoist_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Let { id, name, .. } = stmt {
            self.kinds.insert(*id, VarKind::F64);
            // Keep first binding on duplicates; `hoist_declarations` still panics on it
            self.scopes
                .last_mut()
                .unwrap()
                .entry(name.as_str())
                .or_insert(*id);
        }
    }

    fn hoist_scope(&mut self, stmts: &'a [Stmt]) {
        for stmt in stmts {
            self.hoist_stmt(stmt);
        }
    }

    fn resolve(&self, name: &str) -> Option<BindingId> {
        for scope in self.scopes.iter().rev() {
            if let Some(&binding) = scope.get(name) {
                return Some(binding);
            }
        }
        None
    }

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        match stmt {
            Stmt::Expr(expr) => {
                self.visit_expr_ignored(expr);
            }
            Stmt::Let { name, value, .. } => {
                let mut deps = Vec::new();
                let is_num = self.visit_expr_deps(value, &mut deps);
                if let Some(&target) = self.scopes.last().unwrap().get(name.as_str()) {
                    if is_num {
                        self.deps.push((target, deps));
                    } else {
                        self.kinds.insert(target, VarKind::Dynamic);
                    }
                }
            }
            Stmt::Block(stmts) => {
                self.enter_scope();
                self.hoist_scope(stmts);
                for inner in stmts {
                    self.visit_stmt(inner);
                }
                self.scopes.pop();
            }
            Stmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.visit_expr_ignored(cond);
                self.visit_stmt(then_branch.as_ref());
                if let Some(else_stmt) = else_branch {
                    self.visit_stmt(else_stmt.as_ref());
                }
            }
            Stmt::While { cond, body } => {
                self.visit_expr_ignored(cond);
                self.visit_stmt(body.as_ref());
            }
            Stmt::For {
                init,
                cond,
                update,
                body,
            } => {
                self.enter_scope();
                if let Some(init_stmt) = init {
                    self.hoist_stmt(init_stmt.as_ref());
                    self.visit_stmt(init_stmt.as_ref());
                }
                if let Some(cond_expr) = cond {
                    self.visit_expr_ignored(cond_expr);
                }
                if let Some(update_expr) = update {
                    self.visit_expr_ignored(update_expr);
                }
                self.visit_stmt(body.as_ref());
                self.scopes.pop();
            }
            Stmt::Break | Stmt::Continue => {}
        }
    }

    fn visit_expr_ignored(&mut self, expr: &'a Expr) {
        let mut ignored = Vec::new();
        self.visit_expr_deps(expr, &mut ignored);
    }

    fn visit_expr_deps(&mut self, expr: &'a Expr, deps: &mut Vec<BindingId>) -> bool {
        match expr {
            Expr::Int(_) | Expr::Float(_) => true,
            Expr::Bool(_) | Expr::Str(_) => false,
            Expr::Not(inner) | Expr::ConsoleLog(inner) => {
                self.visit_expr_ignored(inner.as_ref());
                false
            }
            Expr::Ident(name) => {
                if let Some(target) = self.resolve(name) {
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Assign { name, value } => {
                let mut val_deps = Vec::new();
                let val_is_num = self.visit_expr_deps(value.as_ref(), &mut val_deps);
                if let Some(target) = self.resolve(name) {
                    if val_is_num {
                        self.deps.push((target, val_deps));
                    } else {
                        self.kinds.insert(target, VarKind::Dynamic);
                    }
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Update { name, .. } => {
                if let Some(target) = self.resolve(name) {
                    deps.push(target);
                    true
                } else {
                    false
                }
            }
            Expr::Binary { left, op, right } => match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                    let l_ok = self.visit_expr_deps(left.as_ref(), deps);
                    let r_ok = self.visit_expr_deps(right.as_ref(), deps);
                    l_ok && r_ok
                }
                BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => {
                    self.visit_expr_ignored(left.as_ref());
                    self.visit_expr_ignored(right.as_ref());
                    false
                }
            },
            Expr::Logical { left, right, .. } => {
                self.visit_expr_ignored(left.as_ref());
                self.visit_expr_ignored(right.as_ref());
                false
            }
        }
    }

    fn solve(mut self) -> HashMap<BindingId, VarKind> {
        loop {
            let mut changed = false;
            for (target, dep_list) in &self.deps {
                if self.kinds.get(target) == Some(&VarKind::F64)
                    && dep_list
                        .iter()
                        .any(|d| self.kinds.get(d) != Some(&VarKind::F64))
                {
                    self.kinds.insert(*target, VarKind::Dynamic);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        self.kinds
    }
}

pub fn collect_var_kinds(stmts: &[Stmt]) -> HashMap<BindingId, VarKind> {
    let mut collector = VarKindCollector::new();
    collector.hoist_scope(stmts);
    for stmt in stmts {
        collector.visit_stmt(stmt);
    }
    collector.solve()
}
