use std::collections::{HashMap, HashSet};

use crate::ast::{BinOp, BindingId, Expr, Stmt};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VarKind {
    F64,
    Dynamic,
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<VarKind>,
    pub ret: VarKind,
}

pub struct Analysis {
    pub var_kinds: HashMap<BindingId, VarKind>,
    pub fn_sigs: HashMap<String, FnSig>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum KindNode {
    Var(BindingId),
    FnRet(usize),
}

struct VarKindCollector<'a> {
    scopes: Vec<HashMap<&'a str, BindingId>>,
    fn_indices: HashMap<&'a str, usize>,
    fn_params: Vec<Vec<BindingId>>,
    kinds: HashMap<KindNode, VarKind>,
    deps: Vec<(KindNode, Vec<KindNode>)>,
    current_fn: Option<usize>,
}

impl<'a> VarKindCollector<'a> {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            fn_indices: HashMap::new(),
            fn_params: Vec::new(),
            kinds: HashMap::new(),
            deps: Vec::new(),
            current_fn: None,
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn hoist_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Let { id, name, .. } = stmt {
            self.kinds.insert(KindNode::Var(*id), VarKind::F64);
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
            Stmt::FnDecl { .. } => {
                panic!("Compile error: Nested function declarations are not supported yet");
            }
            Stmt::Return(expr) => {
                let fn_idx = self
                    .current_fn
                    .expect("SyntaxError: Illegal return statement outside of function");
                match expr {
                    Some(value) => {
                        let mut deps = Vec::new();
                        let is_num = self.visit_expr_deps(value, &mut deps);
                        if is_num {
                            self.deps.push((KindNode::FnRet(fn_idx), deps));
                        } else {
                            self.kinds
                                .insert(KindNode::FnRet(fn_idx), VarKind::Dynamic);
                        }
                    }
                    None => {
                        self.kinds
                            .insert(KindNode::FnRet(fn_idx), VarKind::Dynamic);
                    }
                }
            }
            Stmt::Expr(expr) => {
                self.visit_expr_ignored(expr);
            }
            Stmt::Let { name, value, .. } => {
                let mut deps = Vec::new();
                let is_num = self.visit_expr_deps(value, &mut deps);
                if let Some(&target) = self.scopes.last().unwrap().get(name.as_str()) {
                    if is_num {
                        self.deps.push((KindNode::Var(target), deps));
                    } else {
                        self.kinds.insert(KindNode::Var(target), VarKind::Dynamic);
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

    fn visit_expr_deps(&mut self, expr: &'a Expr, deps: &mut Vec<KindNode>) -> bool {
        match expr {
            Expr::Int(_) | Expr::Float(_) => true,
            Expr::Bool(_) | Expr::Str(_) => false,
            Expr::Not(inner) => {
                self.visit_expr_ignored(inner.as_ref());
                false
            }
            // TEMPORARY: Remove once `console.log` goes through normal builtin call resolution.
            Expr::ConsoleLog(args) => {
                for arg in args {
                    self.visit_expr_ignored(arg);
                }
                false
            }
            Expr::Ident(name) => {
                if let Some(target) = self.resolve(name) {
                    deps.push(KindNode::Var(target));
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
                        self.deps.push((KindNode::Var(target), val_deps));
                    } else {
                        self.kinds.insert(KindNode::Var(target), VarKind::Dynamic);
                    }
                    deps.push(KindNode::Var(target));
                    true
                } else {
                    false
                }
            }
            Expr::Update { name, .. } => {
                if let Some(target) = self.resolve(name) {
                    deps.push(KindNode::Var(target));
                    true
                } else {
                    false
                }
            }
            Expr::Call { name, args } => {
                if let Some(&fn_idx) = self.fn_indices.get(name.as_str()) {
                    let param_ids = self.fn_params[fn_idx].clone();
                    if args.len() == param_ids.len() {
                        for (arg, param_id) in args.iter().zip(param_ids) {
                            let mut arg_deps = Vec::new();
                            let arg_is_num = self.visit_expr_deps(arg, &mut arg_deps);
                            if arg_is_num {
                                self.deps.push((KindNode::Var(param_id), arg_deps));
                            } else {
                                self.kinds
                                    .insert(KindNode::Var(param_id), VarKind::Dynamic);
                            }
                        }
                        deps.push(KindNode::FnRet(fn_idx));
                        return true;
                    }
                }
                for arg in args {
                    self.visit_expr_ignored(arg);
                }
                false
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

    fn solve(&mut self) {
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
    }
}

fn stmt_always_returns(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Return(_) => true,
        Stmt::Block(stmts) => stmts_always_return(stmts),
        Stmt::If {
            then_branch,
            else_branch: Some(else_stmt),
            ..
        } => stmt_always_returns(then_branch) && stmt_always_returns(else_stmt),
        _ => false,
    }
}

fn stmts_always_return(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_always_returns)
}

pub fn analyze_program(stmts: &[Stmt]) -> Analysis {
    let mut collector = VarKindCollector::new();

    // Pass 1: register all top-level functions (enables forward calls & mutual recursion)
    for stmt in stmts {
        if let Stmt::FnDecl { name, params, .. } = stmt {
            if collector.fn_indices.contains_key(name.as_str()) {
                panic!("Compile error: Function '{name}' is already declared");
            }
            let idx = collector.fn_params.len();
            collector.fn_indices.insert(name.as_str(), idx);
            let mut seen = HashSet::new();
            let mut param_ids = Vec::with_capacity(params.len());
            for p in params {
                if !seen.insert(p.name.as_str()) {
                    panic!(
                        "Compile error: Duplicate parameter '{}' in function '{name}'",
                        p.name
                    );
                }
                collector.kinds.insert(KindNode::Var(p.id), VarKind::F64);
                param_ids.push(p.id);
            }
            collector.fn_params.push(param_ids);
            collector.kinds.insert(KindNode::FnRet(idx), VarKind::F64);
        }
    }

    // Pass 2: analyze each function body in its own scope
    for stmt in stmts {
        if let Stmt::FnDecl { name, params, body } = stmt {
            let idx = collector.fn_indices[name.as_str()];
            collector.scopes = vec![HashMap::new()];
            for p in params {
                collector
                    .scopes
                    .last_mut()
                    .unwrap()
                    .insert(p.name.as_str(), p.id);
            }
            collector.current_fn = Some(idx);
            collector.hoist_scope(body);
            for inner in body {
                collector.visit_stmt(inner);
            }
            if !stmts_always_return(body) {
                collector
                    .kinds
                    .insert(KindNode::FnRet(idx), VarKind::Dynamic);
            }
            collector.current_fn = None;
        }
    }

    // Pass 3: analyze top-level script statements (`main`)
    collector.scopes = vec![HashMap::new()];
    collector.current_fn = None;
    collector.hoist_scope(stmts);
    for stmt in stmts {
        if !matches!(stmt, Stmt::FnDecl { .. }) {
            collector.visit_stmt(stmt);
        }
    }

    collector.solve();

    let mut var_kinds = HashMap::new();
    for (node, kind) in &collector.kinds {
        if let KindNode::Var(id) = *node {
            var_kinds.insert(id, *kind);
        }
    }

    let mut fn_sigs = HashMap::new();
    for (&name, &idx) in &collector.fn_indices {
        let params = collector.fn_params[idx]
            .iter()
            .map(|id| collector.kinds[&KindNode::Var(*id)])
            .collect();
        let ret = collector.kinds[&KindNode::FnRet(idx)];
        fn_sigs.insert(name.to_string(), FnSig { params, ret });
    }

    Analysis { var_kinds, fn_sigs }
}