use ast::{ArraySiteId, BindingId};

use super::VarKind;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum NodeKind {
    Unknown,
    F64,
    ArrF64,
    ArrDyn,
    Dynamic,
}

impl NodeKind {
    pub(super) fn join(self, other: Self) -> Self {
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

    pub(super) fn to_var_kind(self) -> VarKind {
        match self {
            NodeKind::F64 => VarKind::F64,
            NodeKind::ArrF64 => VarKind::ArrF64,
            NodeKind::ArrDyn => VarKind::ArrDyn,
            NodeKind::Dynamic | NodeKind::Unknown => VarKind::Dynamic,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum KindNode {
    Var(BindingId),
    FnRet(usize),
    ArraySite(ArraySiteId),
    Temp(usize),
}

pub(super) enum Constraint {
    Flow { src: KindNode, dst: KindNode },
    ArrAlias(KindNode, KindNode),
    ArrElem { arr: KindNode, elem: KindNode },
    Index { arr: KindNode, result: KindNode },
    Arith { lhs: KindNode, rhs: KindNode, result: KindNode },
    NumericUse(KindNode),
    EscapeArray(KindNode),
}
