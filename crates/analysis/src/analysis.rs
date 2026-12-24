pub mod classes;
mod collect;
mod solver;
mod types;

use std::collections::{HashMap, HashSet};

use ast::{ArraySiteId, BindingId, Stmt};
use types::{Constraint, KindNode, NodeKind};
pub use classes::{
    ARRAY_CLASS, BuiltinClass, CONSOLE_CLASS, ClassDef, GlobalConst, GlobalEntry, MemberType, MethodDef,
    MethodId, MethodKind, PropDef, PropId, STRING_CLASS, TS_SPECS, TsSpec, class_for_kind,
    find_method, find_prop, lookup_class, lookup_global, mangle_ts_method, resolve_global_expr,
};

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
            let pinned = classes::builtin_param_kinds(name.as_str(), params.len());
            for (param_idx, p) in params.iter().enumerate() {
                if !seen.insert(p.name.as_str()) {
                    panic!(
                        "Compile error: Duplicate parameter '{}' in function '{name}'",
                        p.name
                    );
                }
                let initial = pinned
                    .as_ref()
                    .map_or(NodeKind::Unknown, |kinds| kinds[param_idx]);
                analyzer.kinds.insert(KindNode::Var(p.id), initial);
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