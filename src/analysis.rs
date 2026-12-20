use std::collections::{HashMap, HashSet};

use crate::ast::{ArraySiteId, BinOp, BindingId, Expr, Stmt};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VarKind {
    F64,
    ArrF64,
    ArrDyn,
    Dynamic,
}

impl VarKind {
    pub fn is_rc(self) -> bool {
        !matches!(self, VarKind::F64)
    }
}

#[derive(Clone, Debug)]
pub struct FnSig {
    pub params: Vec<VarKind>,
    pub ret: VarKind,
}

pub struct Analysis {
    pub var_kinds: HashMap<BindingId, VarKind>,
    pub fn_sigs: HashMap<String, FnSig>,
    pub array_sites: HashMap<ArraySiteId, VarKind>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum NodeKind {
    Unknown,
    F64,
    ArrF64,
    ArrDyn,
    Dynamic,
}

impl NodeKind {
    fn join(self, other: Self) -> Self {
        use NodeKind::*;
        if self == other {
            return self;
        }
        match (self, other) {
            (Unknown, x) | (x, Unknown) => x,
            (ArrF64, ArrDyn) | (ArrDyn, ArrF64) => ArrDyn,
            _ => Dynamic,
        }
    }

    fn to_var_kind(self) -> VarKind {
        match self {
            NodeKind::F64 => VarKind::F64,
            NodeKind::ArrF64 => VarKind::ArrF64,
            NodeKind::ArrDyn => VarKind::ArrDyn,
            NodeKind::Dynamic | NodeKind::Unknown => VarKind::Dynamic,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum KindNode {
    Var(BindingId),
    FnRet(usize),
    ArraySite(ArraySiteId),
    Temp(usize),
}

enum Constraint {
    Flow { src: KindNode, dst: KindNode },
    ArrAlias(KindNode, KindNode),
    ArrElem { arr: KindNode, elem: KindNode },
    Index { arr: KindNode, result: KindNode },
    Arith { lhs: KindNode, rhs: KindNode, result: KindNode },
    NumericUse(KindNode),
    EscapeArray(KindNode),
}

struct Analyzer<'a> {
    scopes: Vec<HashMap<&'a str, BindingId>>,
    fn_indices: HashMap<&'a str, usize>,
    fn_params: Vec<Vec<BindingId>>,
    array_sites: Vec<ArraySiteId>,
    kinds: HashMap<KindNode, NodeKind>,
    constraints: Vec<Constraint>,
    next_temp: usize,
    current_fn: Option<usize>,
}

impl<'a> Analyzer<'a> {
    fn new() -> Self {
        Self {
            scopes: vec![HashMap::new()],
            fn_indices: HashMap::new(),
            fn_params: Vec::new(),
            array_sites: Vec::new(),
            kinds: HashMap::new(),
            constraints: Vec::new(),
            next_temp: 0,
            current_fn: None,
        }
    }

    fn enter_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn fresh_temp(&mut self, initial: NodeKind) -> KindNode {
        let node = KindNode::Temp(self.next_temp);
        self.next_temp += 1;
        self.kinds.insert(node, initial);
        node
    }

    fn link_flow(&mut self, src: KindNode, dst: KindNode) {
        self.constraints.push(Constraint::Flow { src, dst });
        self.constraints.push(Constraint::ArrAlias(src, dst));
    }

    fn hoist_stmt(&mut self, stmt: &'a Stmt) {
        if let Stmt::Let { id, name, .. } = stmt {
            self.kinds.insert(KindNode::Var(*id), NodeKind::Unknown);
            // Keep first binding on duplicates; `hoist_declarations` still panics on it.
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
                let dst = KindNode::FnRet(fn_idx);
                match expr {
                    Some(value) => {
                        let val_node = self.visit_expr(value);
                        self.link_flow(val_node, dst);
                    }
                    None => {
                        self.kinds.insert(dst, NodeKind::Dynamic);
                    }
                }
            }
            Stmt::Expr(expr) => {
                self.visit_expr(expr);
            }
            Stmt::Let { name, value, .. } => {
                let val_node = self.visit_expr(value);
                if let Some(&target) = self.scopes.last().unwrap().get(name.as_str()) {
                    self.link_flow(val_node, KindNode::Var(target));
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
                self.visit_expr(cond);
                self.visit_stmt(then_branch.as_ref());
                if let Some(else_stmt) = else_branch {
                    self.visit_stmt(else_stmt.as_ref());
                }
            }
            Stmt::While { cond, body } => {
                self.visit_expr(cond);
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
                    self.visit_expr(cond_expr);
                }
                if let Some(update_expr) = update {
                    self.visit_expr(update_expr);
                }
                self.visit_stmt(body.as_ref());
                self.scopes.pop();
            }
            Stmt::Break | Stmt::Continue => {}
        }
    }

    fn visit_expr(&mut self, expr: &'a Expr) -> KindNode {
        match expr {
            Expr::Int(_) | Expr::Float(_) => self.fresh_temp(NodeKind::F64),
            Expr::Bool(_) | Expr::Str(_) => self.fresh_temp(NodeKind::Dynamic),
            Expr::Not(inner) => {
                self.visit_expr(inner.as_ref());
                self.fresh_temp(NodeKind::Dynamic)
            }
            // TEMPORARY: Remove once `console.log` goes through normal builtin call resolution.
            Expr::ConsoleLog(args) => {
                // Read-only: does NOT escape ARR_F64 arrays.
                for arg in args {
                    self.visit_expr(arg);
                }
                self.fresh_temp(NodeKind::Dynamic)
            }
            Expr::Ident(name) => {
                if let Some(target) = self.resolve(name) {
                    KindNode::Var(target)
                } else {
                    self.fresh_temp(NodeKind::Dynamic)
                }
            }
            Expr::Assign { name, value } => {
                let val_node = self.visit_expr(value.as_ref());
                if let Some(target) = self.resolve(name) {
                    let target_node = KindNode::Var(target);
                    self.link_flow(val_node, target_node);
                    target_node
                } else {
                    self.fresh_temp(NodeKind::Dynamic)
                }
            }
            Expr::Update { name, .. } => {
                if let Some(target) = self.resolve(name) {
                    let target_node = KindNode::Var(target);
                    self.constraints.push(Constraint::NumericUse(target_node));
                    target_node
                } else {
                    self.fresh_temp(NodeKind::Dynamic)
                }
            }
            Expr::ArrayLit { site, elements } => {
                let site_node = KindNode::ArraySite(*site);
                self.array_sites.push(*site);
                self.kinds.insert(site_node, NodeKind::ArrF64);
                for elem in elements {
                    let elem_node = self.visit_expr(elem);
                    self.constraints.push(Constraint::ArrElem {
                        arr: site_node,
                        elem: elem_node,
                    });
                }
                site_node
            }
            Expr::NewArray { site, length } => {
                self.visit_expr(length.as_ref());
                let site_node = KindNode::ArraySite(*site);
                self.array_sites.push(*site);
                // `new Array(n)` fills slots with `undefined` (0), so it always starts as ARR_DYN.
                self.kinds.insert(site_node, NodeKind::ArrDyn);
                site_node
            }
            Expr::Index { object, index } => {
                let obj_node = self.visit_expr(object.as_ref());
                self.visit_expr(index.as_ref());
                let result = self.fresh_temp(NodeKind::Unknown);
                self.constraints.push(Constraint::Index {
                    arr: obj_node,
                    result,
                });
                result
            }
            Expr::IndexAssign {
                object,
                index,
                value,
            } => {
                let obj_node = self.visit_expr(object.as_ref());
                self.visit_expr(index.as_ref());
                let val_node = self.visit_expr(value.as_ref());
                self.constraints.push(Constraint::ArrElem {
                    arr: obj_node,
                    elem: val_node,
                });
                val_node
            }
            // TEMPORARY: Only `.length` is supported until objects/builtins land.
            Expr::Member { object, prop } => {
                if prop != "length" {
                    panic!("Compile error: Unsupported property '{prop}' (only 'length' is supported yet)");
                }
                self.visit_expr(object.as_ref());
                self.fresh_temp(NodeKind::F64)
            }
            // TEMPORARY: Only `.push(v)` is supported until objects/builtins land.
            Expr::MethodCall {
                object,
                method,
                args,
            } => {
                if method != "push" {
                    panic!("Compile error: Unsupported method '{method}' (only 'push' is supported yet)");
                }
                if args.len() != 1 {
                    panic!(
                        "Compile error: Method 'push' expects 1 argument, got {}",
                        args.len()
                    );
                }
                let obj_node = self.visit_expr(object.as_ref());
                let elem_node = self.visit_expr(&args[0]);
                self.constraints.push(Constraint::ArrElem {
                    arr: obj_node,
                    elem: elem_node,
                });
                self.fresh_temp(NodeKind::F64)
            }
            Expr::Call { name, args } => {
                if let Some(&fn_idx) = self.fn_indices.get(name.as_str()) {
                    let param_ids = self.fn_params[fn_idx].clone();
                    if args.len() == param_ids.len() {
                        for (arg, param_id) in args.iter().zip(param_ids) {
                            let arg_node = self.visit_expr(arg);
                            self.link_flow(arg_node, KindNode::Var(param_id));
                        }
                        return KindNode::FnRet(fn_idx);
                    }
                }
                for arg in args {
                    self.visit_expr(arg);
                }
                self.fresh_temp(NodeKind::Dynamic)
            }
            Expr::Binary { left, op, right } => {
                let lhs = self.visit_expr(left.as_ref());
                let rhs = self.visit_expr(right.as_ref());
                match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => {
                        let result = self.fresh_temp(NodeKind::Unknown);
                        self.constraints.push(Constraint::Arith { lhs, rhs, result });
                        result
                    }
                    BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge | BinOp::Eq | BinOp::Ne => {
                        self.fresh_temp(NodeKind::Dynamic)
                    }
                }
            }
            Expr::Logical { left, right, .. } => {
                let lhs = self.visit_expr(left.as_ref());
                let rhs = self.visit_expr(right.as_ref());
                // Short-circuit evaluation can return either operand as a `Dynamic` value.
                self.constraints.push(Constraint::EscapeArray(lhs));
                self.constraints.push(Constraint::EscapeArray(rhs));
                self.fresh_temp(NodeKind::Dynamic)
            }
        }
    }

    fn set_kind(&mut self, node: KindNode, next: NodeKind) -> bool {
        let prev = self.kinds.get(&node).copied().unwrap_or(NodeKind::Unknown);
        if prev != next {
            self.kinds.insert(node, next);
            true
        } else {
            false
        }
    }

    fn promote_arr_to_dyn(&mut self, node: KindNode) -> bool {
        if self.kinds.get(&node) == Some(&NodeKind::ArrF64) {
            self.kinds.insert(node, NodeKind::ArrDyn);
            true
        } else {
            false
        }
    }

    fn run_fixpoint(&mut self) {
        loop {
            let mut changed = false;
            for i in 0..self.constraints.len() {
                match self.constraints[i] {
                    Constraint::Flow { src, dst } => {
                        let src_k = self.kinds[&src];
                        let dst_k = self.kinds[&dst];
                        changed |= self.set_kind(dst, dst_k.join(src_k));
                    }
                    Constraint::ArrAlias(a, b) => {
                        let ak = self.kinds[&a];
                        let bk = self.kinds[&b];
                        if matches!(bk, NodeKind::ArrDyn | NodeKind::Dynamic) && ak == NodeKind::ArrF64 {
                            changed |= self.promote_arr_to_dyn(a);
                        }
                        if matches!(ak, NodeKind::ArrDyn | NodeKind::Dynamic) && bk == NodeKind::ArrF64 {
                            changed |= self.promote_arr_to_dyn(b);
                        }
                    }
                    Constraint::ArrElem { arr, elem } => {
                        let ak = self.kinds[&arr];
                        let ek = self.kinds[&elem];
                        if ek != NodeKind::Unknown && ek != NodeKind::F64 && ak == NodeKind::ArrF64 {
                            changed |= self.promote_arr_to_dyn(arr);
                        }
                        if matches!(self.kinds[&arr], NodeKind::ArrDyn | NodeKind::Dynamic)
                            && ek == NodeKind::ArrF64
                        {
                            changed |= self.promote_arr_to_dyn(elem);
                        }
                    }
                    Constraint::Index { arr, result } => {
                        let ak = self.kinds[&arr];
                        let rk = self.kinds[&result];
                        match ak {
                            NodeKind::Unknown => {}
                            NodeKind::ArrF64 => {
                                changed |= self.set_kind(result, rk.join(NodeKind::F64));
                            }
                            NodeKind::ArrDyn | NodeKind::Dynamic | NodeKind::F64 => {
                                changed |= self.set_kind(result, NodeKind::Dynamic);
                            }
                        }
                    }
                    Constraint::Arith { lhs, rhs, result } => {
                        let lk = self.kinds[&lhs];
                        let rk = self.kinds[&rhs];
                        let cur = self.kinds[&result];
                        if lk == NodeKind::F64 && rk == NodeKind::F64 {
                            changed |= self.set_kind(result, cur.join(NodeKind::F64));
                        } else if (lk != NodeKind::Unknown && lk != NodeKind::F64)
                            || (rk != NodeKind::Unknown && rk != NodeKind::F64)
                        {
                            changed |= self.set_kind(result, NodeKind::Dynamic);
                        }
                    }
                    Constraint::NumericUse(node) => {
                        let k = self.kinds[&node];
                        if k != NodeKind::Unknown && k != NodeKind::F64 {
                            changed |= self.set_kind(node, NodeKind::Dynamic);
                        }
                    }
                    Constraint::EscapeArray(node) => {
                        changed |= self.promote_arr_to_dyn(node);
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    fn solve(&mut self) {
        self.run_fixpoint();
        let mut defaulted = false;
        for kind in self.kinds.values_mut() {
            if *kind == NodeKind::Unknown {
                *kind = NodeKind::Dynamic;
                defaulted = true;
            }
        }
        if defaulted {
            self.run_fixpoint();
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
    let mut analyzer = Analyzer::new();

    // Pass 1: register all top-level functions (forward calls & mutual recursion).
    for stmt in stmts {
        if let Stmt::FnDecl { name, params, .. } = stmt {
            if analyzer.fn_indices.contains_key(name.as_str()) {
                panic!("Compile error: Function '{name}' is already declared");
            }
            let idx = analyzer.fn_params.len();
            analyzer.fn_indices.insert(name.as_str(), idx);
            let mut seen = HashSet::new();
            let mut param_ids = Vec::with_capacity(params.len());
            for p in params {
                if !seen.insert(p.name.as_str()) {
                    panic!(
                        "Compile error: Duplicate parameter '{}' in function '{name}'",
                        p.name
                    );
                }
                analyzer
                    .kinds
                    .insert(KindNode::Var(p.id), NodeKind::Unknown);
                param_ids.push(p.id);
            }
            analyzer.fn_params.push(param_ids);
            analyzer
                .kinds
                .insert(KindNode::FnRet(idx), NodeKind::Unknown);
        }
    }

    // Pass 2: analyze each function body in its own lexical scope.
    for stmt in stmts {
        if let Stmt::FnDecl { name, params, body } = stmt {
            let idx = analyzer.fn_indices[name.as_str()];
            analyzer.scopes = vec![HashMap::new()];
            for p in params {
                analyzer
                    .scopes
                    .last_mut()
                    .unwrap()
                    .insert(p.name.as_str(), p.id);
            }
            analyzer.current_fn = Some(idx);
            analyzer.hoist_scope(body);
            for inner in body {
                analyzer.visit_stmt(inner);
            }
            if !stmts_always_return(body) {
                analyzer
                    .kinds
                    .insert(KindNode::FnRet(idx), NodeKind::Dynamic);
            }
            analyzer.current_fn = None;
        }
    }

    // Pass 3: analyze top-level script statements (`main`).
    analyzer.scopes = vec![HashMap::new()];
    analyzer.current_fn = None;
    analyzer.hoist_scope(stmts);
    for stmt in stmts {
        if !matches!(stmt, Stmt::FnDecl { .. }) {
            analyzer.visit_stmt(stmt);
        }
    }

    analyzer.solve();

    let mut var_kinds = HashMap::new();
    for (node, kind) in &analyzer.kinds {
        if let KindNode::Var(id) = *node {
            var_kinds.insert(id, kind.to_var_kind());
        }
    }

    let mut fn_sigs = HashMap::new();
    for (&name, &idx) in &analyzer.fn_indices {
        let params = analyzer.fn_params[idx]
            .iter()
            .map(|id| analyzer.kinds[&KindNode::Var(*id)].to_var_kind())
            .collect();
        let ret = analyzer.kinds[&KindNode::FnRet(idx)].to_var_kind();
        fn_sigs.insert(name.to_string(), FnSig { params, ret });
    }

    let mut array_sites = HashMap::new();
    for &site in &analyzer.array_sites {
        array_sites.insert(site, analyzer.kinds[&KindNode::ArraySite(site)].to_var_kind());
    }

    Analysis {
        var_kinds,
        fn_sigs,
        array_sites,
    }
}