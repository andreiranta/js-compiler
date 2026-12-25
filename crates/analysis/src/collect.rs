use std::collections::HashMap;

use ast::{BinOp, BindingId, Expr, Stmt};

use super::{
    Analyzer,
    classes::{self, GlobalEntry, MethodId, MethodKind, PropId},
    types::{Constraint, KindNode, NodeKind},
};

impl<'a> Analyzer<'a> {
    pub(super) fn new() -> Self {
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

    pub(super) fn hoist_scope(&mut self, stmts: &'a [Stmt]) {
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

    fn resolve_global(&self, expr: &Expr) -> Option<GlobalEntry> {
        classes::resolve_global_expr(expr, &|name| self.resolve(name).is_some())
    }

    pub(super) fn visit_stmt(&mut self, stmt: &'a Stmt) {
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
            Stmt::Let { id, name, value } => {
                if let Some(expr) = value {
                    let val_node = self.visit_expr(expr);
                    if let Some(&target) = self.scopes.last().unwrap().get(name.as_str()) {
                        self.link_flow(val_node, KindNode::Var(target));
                    }
                } else {
                    self.kinds.insert(KindNode::Var(*id), NodeKind::Dynamic);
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
            Expr::Bool(_) | Expr::Null | Expr::Str(_) => self.fresh_temp(NodeKind::Dynamic),
            Expr::Not(inner) => {
                self.visit_expr(inner.as_ref());
                self.fresh_temp(NodeKind::Dynamic)
            }
            Expr::Ident(name) => {
                if let Some(target) = self.resolve(name) {
                    KindNode::Var(target)
                } else if let Some(entry) = classes::lookup_global(name) {
                    match entry {
                        GlobalEntry::Const(c) => self.fresh_temp(c.node_kind()),
                        GlobalEntry::GlobalThis | GlobalEntry::Namespace(_) => {
                            panic!("Compile error: '{name}' cannot be used as a value yet");
                        }
                    }
                } else {
                    panic!("Compile error: Undefined variable '{name}'");
                }
            }
            Expr::Assign { name, value } => {
                let val_node = self.visit_expr(value.as_ref());
                if let Some(target) = self.resolve(name) {
                    let target_node = KindNode::Var(target);
                    self.link_flow(val_node, target_node);
                    target_node
                } else if classes::lookup_global(name).is_some() {
                    panic!("Compile error: Cannot reassign read-only global '{name}'");
                } else {
                    panic!("Compile error: Undefined variable '{name}'");
                }
            }
            Expr::Update { name, .. } => {
                if let Some(target) = self.resolve(name) {
                    let target_node = KindNode::Var(target);
                    self.constraints.push(Constraint::NumericUse(target_node));
                    target_node
                } else if classes::lookup_global(name).is_some() {
                    panic!("Compile error: Cannot modify read-only global '{name}'");
                } else {
                    panic!("Compile error: Undefined variable '{name}'");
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
            Expr::Member { object, prop } => {
                if let Some(entry) = self.resolve_global(object.as_ref()) {
                    return match entry {
                        GlobalEntry::GlobalThis => {
                            let target = classes::lookup_global(prop).unwrap_or_else(|| {
                                panic!(
                                    "Compile error: Property '{prop}' does not exist on 'globalThis'"
                                )
                            });
                            match target {
                                GlobalEntry::Const(c) => self.fresh_temp(c.node_kind()),
                                GlobalEntry::GlobalThis | GlobalEntry::Namespace(_) => {
                                    panic!(
                                        "Compile error: 'globalThis.{prop}' cannot be used as a value yet"
                                    );
                                }
                            }
                        }
                        GlobalEntry::Namespace(class) => {
                            panic!(
                                "Compile error: Unsupported static property '{}.{prop}'",
                                class.name
                            );
                        }
                        GlobalEntry::Const(c) => {
                            panic!(
                                "Compile error: Cannot read property '{prop}' of {}",
                                c.name()
                            );
                        }
                    };
                }
                if matches!(object.as_ref(), Expr::Null) {
                    panic!("Compile error: Cannot read property '{prop}' of null");
                }
                let (_class, prop_def) = classes::find_prop(prop).unwrap_or_else(|| {
                    panic!("Compile error: Unsupported property '{prop}'")
                });
                self.visit_expr(object.as_ref());
                match prop_def.id {
                    PropId::Length => self.fresh_temp(prop_def.ret.to_node_kind()),
                }
            }
            Expr::MethodCall {
                object,
                method,
                args,
            } => {
                if let Some(entry) = self.resolve_global(object.as_ref()) {
                    return match entry {
                        GlobalEntry::GlobalThis => {
                            if classes::lookup_global(method).is_some() {
                                panic!(
                                    "Compile error: 'globalThis.{method}' is not callable"
                                );
                            }
                            panic!(
                                "Compile error: Property '{method}' does not exist on 'globalThis'"
                            );
                        }
                        GlobalEntry::Namespace(class) => {
                            let method_def = class.static_method(method).unwrap_or_else(|| {
                                panic!(
                                    "Compile error: Unsupported static method '{}.{method}'",
                                    class.name
                                )
                            });
                            if !method_def.accepts_argc(args.len()) {
                                panic!(
                                    "Compile error: Method '{}.{method}' expects {} argument(s), got {}",
                                    class.name,
                                    method_def.arity_label(),
                                    args.len()
                                );
                            }
                            // Read-only static call: does NOT escape ARR_F64 arrays.
                            for arg in args {
                                self.visit_expr(arg);
                            }
                            self.fresh_temp(method_def.ret.to_node_kind())
                        }
                        GlobalEntry::Const(c) => {
                            panic!(
                                "Compile error: Cannot call method '{method}' on {}",
                                c.name()
                            );
                        }
                    };
                }
                if matches!(object.as_ref(), Expr::Null) {
                    panic!("Compile error: Cannot call method '{method}' on null");
                }
                let (_class, method_def) = classes::find_method(method).unwrap_or_else(|| {
                    panic!("Compile error: Unsupported method '{method}'")
                });
                if !method_def.accepts_argc(args.len()) {
                    panic!(
                        "Compile error: Method '{method}' expects {} argument(s), got {}",
                        method_def.arity_label(),
                        args.len()
                    );
                }
                let obj_node = self.visit_expr(object.as_ref());
                match method_def.kind {
                    MethodKind::Native(MethodId::ConsoleLog) => {
                        unreachable!("ConsoleLog is a static method");
                    }
                    MethodKind::Ts => {
                        for arg in args {
                            let arg_node = self.visit_expr(arg);
                            if method_def.stores_args {
                                self.constraints.push(Constraint::ArrElem {
                                    arr: obj_node,
                                    elem: arg_node,
                                });
                            }
                        }
                    }
                }
                self.fresh_temp(method_def.ret.to_node_kind())
            }
            Expr::Call { name, args } => {
                if name == "__rt_array_push" {
                    if args.len() != 2 {
                        panic!(
                            "Compile error: '__rt_array_push' expects 2 arguments, got {}",
                            args.len()
                        );
                    }
                    let obj_node = self.visit_expr(&args[0]);
                    let elem_node = self.visit_expr(&args[1]);
                    self.constraints.push(Constraint::ArrElem {
                        arr: obj_node,
                        elem: elem_node,
                    });
                    return self.fresh_temp(NodeKind::F64);
                }
                if name == "__rt_array_pop" {
                    if args.len() != 1 {
                        panic!(
                            "Compile error: '__rt_array_pop' expects 1 argument, got {}",
                            args.len()
                        );
                    }
                    self.visit_expr(&args[0]);
                    return self.fresh_temp(NodeKind::Dynamic);
                }
                if name == "__rt_array_shift" {
                    if args.len() != 1 {
                        panic!(
                            "Compile error: '__rt_array_shift' expects 1 argument, got {}",
                            args.len()
                        );
                    }
                    self.visit_expr(&args[0]);
                    return self.fresh_temp(NodeKind::Dynamic);
                }
                if name == "__rt_string_char_code_at" {
                    if args.len() != 2 {
                        panic!(
                            "Compile error: '__rt_string_char_code_at' expects 2 arguments, got {}",
                            args.len()
                        );
                    }
                    for arg in args {
                        self.visit_expr(arg);
                    }
                    return self.fresh_temp(NodeKind::F64);
                }
                if name == "__rt_string_slice" {
                    if args.len() != 3 {
                        panic!(
                            "Compile error: '__rt_string_slice' expects 3 arguments, got {}",
                            args.len()
                        );
                    }
                    for arg in args {
                        self.visit_expr(arg);
                    }
                    return self.fresh_temp(NodeKind::Dynamic);
                }
                if name == "__rt_string_concat" {
                    if args.len() != 2 {
                        panic!(
                            "Compile error: '__rt_string_concat' expects 2 arguments, got {}",
                            args.len()
                        );
                    }
                    for arg in args {
                        self.visit_expr(arg);
                    }
                    return self.fresh_temp(NodeKind::Dynamic);
                }
                if name == "__rt_string_from_char_code" {
                    if args.len() != 1 {
                        panic!(
                            "Compile error: '__rt_string_from_char_code' expects 1 argument, got {}",
                            args.len()
                        );
                    }
                    self.visit_expr(&args[0]);
                    return self.fresh_temp(NodeKind::Dynamic);
                }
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
}
