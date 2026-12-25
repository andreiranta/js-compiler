use ast::Expr;

use super::VarKind;
use super::types::NodeKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalConst {
    Undefined,
    NaN,
    Infinity,
}

impl GlobalConst {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::NaN => "NaN",
            Self::Infinity => "Infinity",
        }
    }

    pub(super) const fn node_kind(self) -> NodeKind {
        match self {
            Self::Undefined => NodeKind::Dynamic,
            Self::NaN | Self::Infinity => NodeKind::F64,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum GlobalEntry {
    GlobalThis,
    Namespace(&'static ClassDef),
    Const(GlobalConst),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltinClass {
    Console,
    Array,
    String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropId {
    Length,
}

/// Only native/kernel methods live here. TS stdlib methods use `MethodKind::Ts`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodId {
    ConsoleLog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodKind {
    Native(MethodId),
    Ts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsSpec {
    F64,        // (ArrF64, F64, F64, ...)
    ArrF64Dyn,  // (ArrF64, Dynamic, Dynamic, ...)
    ArrDyn,     // (ArrDyn, Dynamic, Dynamic, ...)
    Any,        // (Dynamic, Dynamic, Dynamic, ...)
}

pub const TS_SPECS: &[TsSpec] = &[
    TsSpec::F64,
    TsSpec::ArrF64Dyn,
    TsSpec::ArrDyn,
    TsSpec::Any,
];

impl TsSpec {
    pub const fn suffix(self) -> &'static str {
        match self {
            TsSpec::F64 => "f64",
            TsSpec::ArrF64Dyn => "f64_dyn",
            TsSpec::ArrDyn => "dyn",
            TsSpec::Any => "any",
        }
    }

    pub fn from_suffix(suffix: &str) -> Option<Self> {
        match suffix {
            "f64" => Some(TsSpec::F64),
            "f64_dyn" => Some(TsSpec::ArrF64Dyn),
            "dyn" => Some(TsSpec::ArrDyn),
            "any" => Some(TsSpec::Any),
            _ => None,
        }
    }

    pub(super) fn receiver_kind(self, class: BuiltinClass) -> NodeKind {
        match (class, self) {
            (BuiltinClass::Array, TsSpec::F64 | TsSpec::ArrF64Dyn) => NodeKind::ArrF64,
            (BuiltinClass::Array, TsSpec::ArrDyn) => NodeKind::ArrDyn,
            _ => NodeKind::Dynamic,
        }
    }

    pub(super) fn arg_kind(self) -> NodeKind {
        match self {
            TsSpec::F64 => NodeKind::F64,
            TsSpec::ArrF64Dyn | TsSpec::ArrDyn | TsSpec::Any => NodeKind::Dynamic,
        }
    }
}

pub fn mangle_ts_method(class_name: &str, method_name: &str, spec: TsSpec) -> String {
    format!("__builtin_{class_name}__{method_name}__{}", spec.suffix())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberType {
    F64,
    Dynamic,
    Void,
}

impl MemberType {
    pub(super) fn to_node_kind(self) -> NodeKind {
        match self {
            MemberType::F64 => NodeKind::F64,
            MemberType::Dynamic | MemberType::Void => NodeKind::Dynamic,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PropDef {
    pub id: PropId,
    pub name: &'static str,
    pub ret: MemberType,
}

#[derive(Debug, Clone, Copy)]
pub struct MethodDef {
    pub kind: MethodKind,
    pub name: &'static str,
    pub min_args: usize,
    pub max_args: Option<usize>, // None = variadic
    pub ret: MemberType,
    pub mutates_self: bool,
    pub stores_args: bool, // true if the method stores its arguments in the object (e.g., Array.push). Useful to know if we need to promote from f64[] to dyn[].
}

pub fn lookup_global(name: &str) -> Option<GlobalEntry> {
    match name {
        "globalThis" => Some(GlobalEntry::GlobalThis),
        "console" => Some(GlobalEntry::Namespace(&CONSOLE_CLASS)),
        "undefined" => Some(GlobalEntry::Const(GlobalConst::Undefined)),
        "NaN" => Some(GlobalEntry::Const(GlobalConst::NaN)),
        "Infinity" => Some(GlobalEntry::Const(GlobalConst::Infinity)),
        _ => None,
    }
}

/// Resolves `expr` against the compile-time `globalThis` root without stripping prefixes.
///
/// - Bare identifier: yields `None` when shadowed locally; otherwise checks `lookup_global`.
/// - `globalThis.<prop>`: skips lexical scope (unless `globalThis` itself is shadowed) and
///   checks only `lookup_global(prop)`, panicking if missing.
pub fn resolve_global_expr(
    expr: &Expr,
    is_shadowed: &impl Fn(&str) -> bool,
) -> Option<GlobalEntry> {
    match expr {
        Expr::Ident(name) => {
            if is_shadowed(name) {
                None
            } else {
                lookup_global(name)
            }
        }
        Expr::Member { object, prop } => {
            match resolve_global_expr(object.as_ref(), is_shadowed) {
                Some(GlobalEntry::GlobalThis) => {
                    Some(lookup_global(prop).unwrap_or_else(|| {
                        panic!("Compile error: Property '{prop}' does not exist on 'globalThis'")
                    }))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

impl MethodDef {
    pub const fn native(
        id: MethodId,
        name: &'static str,
        min_args: usize,
        max_args: Option<usize>,
        ret: MemberType,
        mutates_self: bool,
        stores_args: bool,
    ) -> Self {
        Self {
            kind: MethodKind::Native(id),
            name,
            min_args,
            max_args,
            ret,
            mutates_self,
            stores_args,
        }
    }

    pub const fn ts(
        name: &'static str,
        argc: usize,
        ret: MemberType,
        mutates_self: bool,
        stores_args: bool,
    ) -> Self {
        Self {
            kind: MethodKind::Ts,
            name,
            min_args: argc,
            max_args: Some(argc),
            ret,
            mutates_self,
            stores_args,
        }
    }

    pub fn accepts_argc(&self, argc: usize) -> bool {
        argc >= self.min_args && self.max_args.map_or(true, |max| argc <= max)
    }

    pub fn arity_label(&self) -> String {
        match self.max_args {
            Some(max) if max == self.min_args => self.min_args.to_string(),
            Some(max) => format!("{}..={max}", self.min_args),
            None => format!("at least {}", self.min_args),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ClassDef {
    pub kind: BuiltinClass,
    pub name: &'static str,
    pub props: &'static [PropDef],
    pub methods: &'static [MethodDef],
    pub static_methods: &'static [MethodDef],
}

impl ClassDef {
    pub fn prop(&self, name: &str) -> Option<&'static PropDef> {
        self.props.iter().find(|prop| prop.name == name)
    }

    pub fn method(&self, name: &str) -> Option<&'static MethodDef> {
        self.methods.iter().find(|method| method.name == name)
    }

    pub fn static_method(&self, name: &str) -> Option<&'static MethodDef> {
        self.static_methods.iter().find(|method| method.name == name)
    }
}

pub const CONSOLE_CLASS: ClassDef = ClassDef {
    kind: BuiltinClass::Console,
    name: "console",
    props: &[],
    methods: &[],
    static_methods: &[MethodDef::native(
        MethodId::ConsoleLog,
        "log",
        0,
        None,
        MemberType::Void,
        false,
        false,
    )],
};

pub const ARRAY_CLASS: ClassDef = ClassDef {
    kind: BuiltinClass::Array,
    name: "Array",
    props: &[PropDef {
        id: PropId::Length,
        name: "length",
        ret: MemberType::F64,
    }],
    methods: &[
        MethodDef::ts("push", 1, MemberType::F64, true, true),
        MethodDef::ts("pop", 0, MemberType::Dynamic, true, false),
        MethodDef::ts("shift", 0, MemberType::Dynamic, true, false),
        MethodDef::ts("indexOf", 1, MemberType::F64, false, false),
    ],
    static_methods: &[],
};

pub const STRING_CLASS: ClassDef = ClassDef {
    kind: BuiltinClass::String,
    name: "String",
    props: &[PropDef {
        id: PropId::Length,
        name: "length",
        ret: MemberType::F64,
    }],
    methods: &[
        MethodDef::ts("charCodeAt", 1, MemberType::F64, false, false),
        MethodDef::ts("slice", 2, MemberType::Dynamic, false, false),
    ],
    static_methods: &[],
};

pub const BUILTIN_CLASSES: &[&ClassDef] = &[&CONSOLE_CLASS, &ARRAY_CLASS, &STRING_CLASS];

pub fn lookup_class(name: &str) -> Option<&'static ClassDef> {
    BUILTIN_CLASSES
        .iter()
        .copied()
        .find(|class| class.name == name)
}

pub fn class_for_kind(kind: VarKind) -> Option<&'static ClassDef> {
    match kind {
        VarKind::ArrF64 | VarKind::ArrDyn => Some(&ARRAY_CLASS),
        _ => None,
    }
}

pub fn find_prop(name: &str) -> Option<(&'static ClassDef, &'static PropDef)> {
    BUILTIN_CLASSES
        .iter()
        .copied()
        .find_map(|class| class.prop(name).map(|prop| (class, prop)))
}

pub fn find_method(name: &str) -> Option<(&'static ClassDef, &'static MethodDef)> {
    BUILTIN_CLASSES
        .iter()
        .copied()
        .find_map(|class| class.method(name).map(|method| (class, method)))
}

/// Automatically derives pinned parameter kinds for any
/// `__builtin_{Class}__{method}__{spec}` function.
pub(super) fn builtin_param_kinds(name: &str, argc: usize) -> Option<Vec<NodeKind>> {
    let rest = name.strip_prefix("__builtin_")?;
    let mut parts = rest.split("__");
    let class_name = parts.next()?;
    let method_name = parts.next()?;
    let suffix = parts.next()?;
    if parts.next().is_some() {
        return None;
    }

    let class = lookup_class(class_name)?;
    let method = class.method(method_name)?;
    if method.kind != MethodKind::Ts || argc == 0 || !method.accepts_argc(argc - 1) {
        return None;
    }
    let spec = TsSpec::from_suffix(suffix)?;

    let mut kinds = Vec::with_capacity(argc);
    kinds.push(spec.receiver_kind(class.kind));
    for _ in 1..argc {
        kinds.push(spec.arg_kind());
    }
    Some(kinds)
}