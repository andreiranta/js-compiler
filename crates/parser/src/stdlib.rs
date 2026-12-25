use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BindingPattern, ClassElement, MethodDefinitionKind, PropertyKey, Statement,
};
use oxc_parser::Parser;
use oxc_span::SourceType;

use ast::{Param, Stmt};

use super::{IdGen, stmt};

// Kept in sync with `TS_SPECS` in `crates/analysis/src/classes.rs`
// so `parser` does not need a dependency on `analysis`.
const TS_SPEC_SUFFIXES: &[&str] = &["f64", "f64_dyn", "dyn", "any"];
const STDLIB_FILES: &[(&str, &str)] = &[
    ("stdlib/array.ts", include_str!("../../../stdlib/array.ts")),
    ("stdlib/string.ts", include_str!("../../../stdlib/string.ts")),
];

pub(super) fn parse_stdlib(ids: &mut IdGen) -> Vec<Stmt> {
    let mut out = Vec::new();
    for &(path, source) in STDLIB_FILES {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
        if !parsed.diagnostics.is_empty() {
            panic!("Syntax errors in {path}: {:?}", parsed.diagnostics);
        }

        for top_stmt in &parsed.program.body {
            let Statement::ClassDeclaration(class) = top_stmt else {
                panic!("Unsupported top-level statement in {path} (expected class declaration)");
            };
            let class_name = class
                .id
                .as_ref()
                .unwrap_or_else(|| panic!("Stdlib class in {path} must have a name"))
                .name
                .as_str();

            for element in &class.body.body {
                let ClassElement::MethodDefinition(method) = element else {
                    continue;
                };
                if method.kind != MethodDefinitionKind::Method || method.r#static {
                    panic!("Unsupported class member in {path} (only instance methods yet)");
                }
                let PropertyKey::StaticIdentifier(method_ident) = &method.key else {
                    panic!("Computed method names are not supported in {path}");
                };
                let method_name = method_ident.name.as_str();
                let body = method.value.body.as_ref().unwrap_or_else(|| {
                    panic!("Stdlib method '{class_name}.{method_name}' must have a body")
                });

                // Collect parameter names once, then emit one freshly-ID'd FnDecl per spec.
                let mut param_names = Vec::with_capacity(method.value.params.items.len());
                for param in &method.value.params.items {
                    // Match `FnDecl` in `crates/parser/src/stmt.rs` if your `oxc_ast`
                    // version wraps this as `param.pattern.kind` (`BindingPatternKind`).
                    let BindingPattern::BindingIdentifier(ident) = &param.pattern else {
                        panic!("Unsupported parameter pattern in '{class_name}.{method_name}'");
                    };
                    param_names.push(ident.name.to_string());
                }

                let prev_in_method = ids.in_method;
                ids.in_method = true;
                for &suffix in TS_SPEC_SUFFIXES {
                    let mut params = Vec::with_capacity(1 + param_names.len());
                    params.push(Param {
                        id: ids.binding(),
                        name: "__self".to_string(),
                    });
                    for name in &param_names {
                        params.push(Param {
                            id: ids.binding(),
                            name: name.clone(),
                        });
                    }

                    let stmts = body
                        .statements
                        .iter()
                        .map(|s| stmt::deal_with_stmt(s, ids))
                        .collect();

                    out.push(Stmt::FnDecl {
                        name: format!("__builtin_{class_name}__{method_name}__{suffix}"),
                        params,
                        body: stmts,
                    });
                }
                ids.in_method = prev_in_method;
            }
        }
    }
    out
}