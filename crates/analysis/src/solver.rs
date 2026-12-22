use super::{
    Analyzer,
    types::{Constraint, KindNode, NodeKind},
};

impl<'a> Analyzer<'a> {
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

    pub(super) fn solve(&mut self) {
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
