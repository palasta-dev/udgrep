//! Compiling a parsed request against a corpus and enumerating its matches.
//!
//! Semantics:
//! - all `pattern` items form one pattern; a node named twice gets both sets of constraints;
//! - request nodes map to distinct graph nodes (a name ending in `$` is exempt), across
//!   `with`/`without` items too;
//! - each pattern edge clause binds one graph edge, so parallel edges (a basic edge and its
//!   enhanced copy) give separate matches;
//! - a `without` item drops a match when it can be extended to satisfy every clause of the item;
//!   a `with` item keeps only matches that can.

use crate::corpus::{Corpus, Sentence, Sym};
use crate::query::{
    self, Clause, CmpOp, EdgeRel, EdgeSpec, FeatTest, GlobalKind, Item, ItemKind, Operand, Order,
    Test,
};
use crate::strre::StrRegex;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

#[derive(Debug, Clone)]
pub struct RequestError(pub String);

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<query::ParseError> for RequestError {
    fn from(e: query::ParseError) -> Self {
        RequestError(e.0)
    }
}

const UNBOUND: u32 = u32::MAX;

enum CTest {
    Never,
    Always,
    Eq(Vec<Sym>),
    Ne(Vec<Sym>),
    /// Regex, whether it must match, and a cache per value symbol: 0 unknown, 1 match, 2 no match.
    Re(StrRegex, bool, Vec<AtomicU8>),
    Present,
    Absent,
    Num(CmpOp, f64),
}

struct CFeat {
    /// None when no node in the corpus has the feature.
    name: Option<Sym>,
    test: CTest,
}

/// One feature structure: all tests must hold.
type CFs = Vec<CFeat>;

struct CNode {
    /// AND over clauses, OR over each clause's alternatives.
    clauses: Vec<Vec<CFs>>,
    injective: bool,
}

struct CEdge {
    name: Option<String>,
    src: Option<usize>,
    tgt: Option<usize>,
    /// Indexed by label id.
    ok: Vec<bool>,
}

enum COperand {
    /// A node feature; the name is kept for error messages.
    Feat(usize, Option<Sym>, String),
    /// `X.__id__`: the node's position.
    NodeId(usize),
    /// `X.__out__`: how many edges leave the node.
    NodeOut(usize),
    /// `e.label`, as compact text.
    EdgeLabel(usize),
    /// `e.length`
    EdgeLength(usize),
    /// `e.delta`
    EdgeDelta(usize),
    /// `e.1`, `e.enhanced`, ...
    EdgeFeat(usize, String),
    Meta(String),
    Str(String),
    Re(StrRegex),
    Num(f64),
}

impl COperand {
    fn node(&self) -> Option<usize> {
        match self {
            COperand::Feat(n, ..) | COperand::NodeId(n) | COperand::NodeOut(n) => Some(*n),
            _ => None,
        }
    }
    fn edge(&self) -> Option<usize> {
        match self {
            COperand::EdgeLabel(e)
            | COperand::EdgeLength(e)
            | COperand::EdgeDelta(e)
            | COperand::EdgeFeat(e, _) => Some(*e),
            _ => None,
        }
    }
}

/// A string test on a metadata value, from a `global` item.
enum MetaTest {
    Eq(Vec<String>),
    Ne(Vec<String>),
    Re(StrRegex, bool),
    Present,
}

enum CCheck {
    Order {
        a: usize,
        b: usize,
        kind: Order,
    },
    Cmp {
        lhs: COperand,
        op: CmpOp,
        rhs: COperand,
    },
    Has {
        node: usize,
        feat: Option<Sym>,
        present: bool,
    },
    HasMeta {
        feat: String,
        present: bool,
    },
    MetaTest {
        feat: String,
        test: MetaTest,
    },
    Global {
        kind: GlobalKind,
        positive: bool,
    },
    Distance {
        delta: bool,
        a: usize,
        b: usize,
        op: CmpOp,
        n: i64,
    },
    /// `e1 << e2`: e1 lies inside e2.
    EdgeInside {
        inner: usize,
        outer: usize,
    },
    EdgeRel {
        a: usize,
        b: usize,
        rel: EdgeRel,
    },
    /// `X << e`: the node lies strictly between the ends of e.
    NodeInEdge {
        node: usize,
        edge: usize,
    },
    Dominance {
        a: usize,
        b: usize,
    },
    /// Node constraints a `with`/`without` item adds to a pattern node.
    NodeFs {
        node: usize,
        alts: Vec<CFs>,
    },
}

impl CCheck {
    fn nodes(&self) -> Vec<usize> {
        match self {
            CCheck::Order { a, b, .. }
            | CCheck::Dominance { a, b }
            | CCheck::Distance { a, b, .. } => vec![*a, *b],
            CCheck::Cmp { lhs, rhs, .. } => [lhs, rhs].iter().filter_map(|o| o.node()).collect(),
            CCheck::Has { node, .. }
            | CCheck::NodeFs { node, .. }
            | CCheck::NodeInEdge { node, .. } => vec![*node],
            CCheck::HasMeta { .. }
            | CCheck::MetaTest { .. }
            | CCheck::Global { .. }
            | CCheck::EdgeInside { .. }
            | CCheck::EdgeRel { .. } => vec![],
        }
    }

    /// Named edge clauses the check reads.
    fn edges(&self) -> Vec<usize> {
        match self {
            CCheck::Cmp { lhs, rhs, .. } => [lhs, rhs].iter().filter_map(|o| o.edge()).collect(),
            CCheck::EdgeInside { inner, outer } => vec![*inner, *outer],
            CCheck::EdgeRel { a, b, .. } => vec![*a, *b],
            CCheck::NodeInEdge { edge, .. } => vec![*edge],
            _ => vec![],
        }
    }
}

enum Step {
    /// Bind a node by trying every graph node in order.
    Scan(usize),
    /// Bind edge clause `e`'s target through the out-edges of its bound source.
    Out(usize),
    /// Bind edge clause `e`'s source through the in-edges of its bound target.
    In(usize),
    /// Both ends bound: a named edge tries each parallel edge, an unnamed one only has to exist.
    Between(usize),
    /// An edge clause with a `*` end: the bound end must have such an edge.
    Star(usize),
    /// Bind node `.1` to the position right after (`true`) or before node `.0`, from `X < Y`.
    Next(usize, usize, bool),
    Check(usize),
}

struct Plan {
    steps: Vec<Step>,
}

struct Ext {
    kind: ItemKind,
    plan: Plan,
}

pub struct Request {
    names: Vec<String>,
    n_pos: usize,
    nodes: Vec<CNode>,
    edges: Vec<CEdge>,
    checks: Vec<CCheck>,
    plan: Plan,
    exts: Vec<Ext>,
    /// Sentences worth searching, ascending; None means all.
    candidates: Option<Vec<u32>>,
    out_order: Vec<usize>,
    named_edges: Vec<usize>,
    /// Ext index of each `Whether` item, in order.
    whether: Vec<usize>,
}

#[derive(Debug, Clone)]
pub struct Match {
    pub sent: u32,
    /// Node position for each pattern node, in request order.
    pub nodes: Vec<u32>,
    /// (edge clause, source, label id, target) for each named edge.
    pub edges: Vec<(usize, u32, u32, u32)>,
}

struct Builder<'c> {
    corpus: &'c Corpus,
    names: Vec<String>,
    index: HashMap<String, usize>,
    /// Named edge clauses in scope.
    edge_index: HashMap<String, usize>,
    nodes: Vec<CNode>,
    edges: Vec<CEdge>,
    checks: Vec<CCheck>,
}

/// The edge clauses and checks an item added.
type Added = (Vec<usize>, Vec<usize>);

/// Why two feature structures for the same node can't be merged.
enum Clash {
    /// No node could pass both.
    Inconsistent,
    /// A regex and another test on the same feature, which Grew refuses.
    Regex(String),
}

/// One test standing for both `a` and `b` on the same feature, as Grew merges them.
fn merge_test(name: &str, a: &Test, b: &Test) -> Result<Test, Clash> {
    use Test::*;
    Ok(match (a, b) {
        (ReEq(_) | ReNe(_), _) | (_, ReEq(_) | ReNe(_)) => {
            return Err(Clash::Regex(name.to_string()))
        }
        (Absent, Absent) => Absent,
        (Absent, _) | (_, Absent) => return Err(Clash::Inconsistent),
        (Present, t) | (t, Present) => t.clone(),
        (Eq(x), Eq(y)) => Eq(x.iter().filter(|v| y.contains(v)).cloned().collect()),
        (Eq(x), Ne(y)) | (Ne(y), Eq(x)) => {
            Eq(x.iter().filter(|v| !y.contains(v)).cloned().collect())
        }
        (Ne(x), Ne(y)) => Ne(x
            .iter()
            .chain(y.iter().filter(|v| !x.contains(v)))
            .cloned()
            .collect()),
        (Num(..), t) | (t, Num(..)) => t.clone(),
    })
    .and_then(|t| match &t {
        Eq(v) if v.is_empty() => Err(Clash::Inconsistent),
        _ => Ok(t),
    })
}

fn merge_fs(a: &[FeatTest], b: &[FeatTest]) -> Result<Vec<FeatTest>, Clash> {
    let mut out = a.to_vec();
    for f in b {
        match out.iter().position(|g| g.name == f.name) {
            Some(i) => out[i].test = merge_test(&f.name, &out[i].test, &f.test)?,
            None => out.push(f.clone()),
        }
    }
    Ok(out)
}

/// Merges the clauses `X [..]` given for one node into one disjunction, as Grew does.
fn merge_clauses(clauses: &[&Vec<Vec<FeatTest>>]) -> Result<Vec<Vec<FeatTest>>, Clash> {
    let mut alts: Vec<Vec<FeatTest>> = clauses[0].clone();
    for c in &clauses[1..] {
        let mut next = Vec::new();
        let mut regex = None;
        for a in &alts {
            for b in c.iter() {
                match merge_fs(a, b) {
                    Ok(fs) => next.push(fs),
                    Err(Clash::Regex(n)) => regex = Some(n),
                    Err(Clash::Inconsistent) => {}
                }
            }
        }
        if let Some(n) = regex {
            return Err(Clash::Regex(n));
        }
        if next.is_empty() {
            return Err(Clash::Inconsistent);
        }
        alts = next;
    }
    Ok(alts)
}

impl<'c> Builder<'c> {
    fn node(&mut self, name: &str) -> usize {
        if let Some(&i) = self.index.get(name) {
            return i;
        }
        let i = self.names.len();
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), i);
        self.nodes.push(CNode {
            clauses: Vec::new(),
            injective: !name.ends_with('$'),
        });
        i
    }

    fn known(&self, name: &str) -> Result<usize, RequestError> {
        self.index
            .get(name)
            .copied()
            .ok_or_else(|| RequestError(format!("Identifier '{name}' not found")))
    }

    fn known_edge(&self, name: &str) -> Result<usize, RequestError> {
        self.edge_index
            .get(name)
            .copied()
            .ok_or_else(|| RequestError(format!("Edge identifier '{name}' not found")))
    }

    /// The compact text a request label stands for under the corpus config.
    fn label_text(&self, l: &str) -> String {
        let c = self.corpus.config;
        c.compact(&c.parse_label(l, false))
    }

    fn feat(&self, f: &FeatTest) -> CFeat {
        let syms = &self.corpus.syms;
        let name = syms.get(&f.name);
        let vals = |vs: &Vec<String>| vs.iter().filter_map(|v| syms.get(v)).collect::<Vec<_>>();
        let test = match &f.test {
            Test::Eq(vs) => {
                let v = vals(vs);
                if v.is_empty() || name.is_none() {
                    CTest::Never
                } else {
                    CTest::Eq(v)
                }
            }
            Test::Ne(vs) => {
                if name.is_none() {
                    CTest::Never
                } else {
                    CTest::Ne(vals(vs))
                }
            }
            Test::ReEq(re) | Test::ReNe(re) => {
                if name.is_none() {
                    CTest::Never
                } else {
                    let cache = (0..syms.len()).map(|_| AtomicU8::new(0)).collect();
                    CTest::Re(re.clone(), matches!(f.test, Test::ReEq(_)), cache)
                }
            }
            Test::Present => {
                if name.is_none() {
                    CTest::Never
                } else {
                    CTest::Present
                }
            }
            Test::Absent => {
                if name.is_none() {
                    CTest::Always
                } else {
                    CTest::Absent
                }
            }
            Test::Num(op, n) => {
                if name.is_none() {
                    CTest::Never
                } else {
                    CTest::Num(*op, *n)
                }
            }
        };
        CFeat { name, test }
    }

    fn edge_ok(&self, spec: &EdgeSpec) -> Vec<bool> {
        self.corpus
            .labels
            .iter()
            .map(|l| match spec {
                EdgeSpec::Any => true,
                EdgeSpec::Labels(ls) => ls.iter().any(|x| self.label_text(x) == l.compact),
                EdgeSpec::NotLabels(ls) => !ls.iter().any(|x| self.label_text(x) == l.compact),
                EdgeSpec::Re(re) => re.full_match(&l.compact),
                EdgeSpec::Feats(tests) => tests.iter().all(|t| {
                    let v = l.get(&t.name);
                    match &t.test {
                        Test::Eq(vs) => v.is_some_and(|v| vs.iter().any(|x| x == v)),
                        Test::Ne(vs) => v.is_some_and(|v| !vs.iter().any(|x| x == v)),
                        Test::ReEq(re) => v.is_some_and(|v| re.full_match(v)),
                        Test::ReNe(re) => v.is_some_and(|v| !re.full_match(v)),
                        Test::Present => v.is_some(),
                        Test::Absent => v.is_none(),
                        Test::Num(op, n) => v
                            .and_then(|v| v.parse::<f64>().ok())
                            .is_some_and(|x| num_cmp(x, *op, *n)),
                    }
                }),
            })
            .collect()
    }

    fn operand(&self, o: &Operand) -> Result<COperand, RequestError> {
        Ok(match o {
            Operand::Feat(n, f)
                if !self.index.contains_key(n) && self.edge_index.contains_key(n) =>
            {
                let e = self.edge_index[n];
                match f.as_str() {
                    "label" => COperand::EdgeLabel(e),
                    "length" => COperand::EdgeLength(e),
                    "delta" => COperand::EdgeDelta(e),
                    _ => COperand::EdgeFeat(e, f.clone()),
                }
            }
            Operand::Feat(n, f) if f == "__id__" => COperand::NodeId(self.known(n)?),
            Operand::Feat(n, f) if f == "__out__" => COperand::NodeOut(self.known(n)?),
            Operand::Feat(n, f) => {
                COperand::Feat(self.known(n)?, self.corpus.syms.get(f), f.clone())
            }
            Operand::Meta(f) => COperand::Meta(f.clone()),
            Operand::Str(s) => COperand::Str(s.clone()),
            Operand::Re(r) => COperand::Re(r.clone()),
            Operand::Num(n) => COperand::Num(*n),
        })
    }

    /// A node's feature structure. When a feature comes twice, Grew tests the later ones as if
    /// the node didn't have it: `!f` passes and anything else fails.
    fn node_fs(&self, fs: &[FeatTest]) -> CFs {
        let mut out = Vec::new();
        for (i, f) in fs.iter().enumerate() {
            if fs[..i].iter().any(|g| g.name == f.name) {
                if !matches!(f.test, Test::Absent) {
                    out.push(CFeat {
                        name: None,
                        test: CTest::Never,
                    });
                }
                continue;
            }
            out.push(self.feat(f));
        }
        out
    }

    /// Adds an item's clauses. Returns (edge clause ids, check ids) it added, or None when the
    /// node clauses can't all hold together. `what` names the item for errors.
    fn add(&mut self, clauses: &[Clause], what: &str) -> Result<Option<Added>, RequestError> {
        // A node with several `X [..]` clauses gets them merged into one.
        let mut by_node: HashMap<&str, Vec<&Vec<Vec<FeatTest>>>> = HashMap::new();
        for c in clauses {
            if let Clause::Node { name, alts } = c {
                by_node.entry(name).or_default().push(alts);
            }
        }
        let mut merged: HashMap<String, Option<Vec<Vec<FeatTest>>>> = HashMap::new();
        for (name, cs) in by_node {
            if cs.len() < 2 {
                continue;
            }
            match merge_clauses(&cs) {
                Ok(m) => {
                    merged.insert(name.to_string(), Some(m));
                }
                Err(Clash::Regex(f)) => {
                    return Err(RequestError(format!(
                        "Feature '{f}', Cannot build a pattern with these constraints"
                    )))
                }
                Err(Clash::Inconsistent) => {
                    if what.starts_with("`without`") {
                        return Ok(None);
                    }
                    return Err(RequestError(format!(
                        "Feature structures declared in the {what} are inconsistent"
                    )));
                }
            }
        }
        let from = self.names.len();
        // Nodes first, so constraints can refer to nodes declared later in the same item.
        for c in clauses {
            match c {
                Clause::Node { name, .. } => {
                    self.node(name);
                }
                Clause::Edge { src, tgt, .. } => {
                    for n in [src, tgt].into_iter().flatten() {
                        self.node(n);
                    }
                }
                _ => {}
            }
        }
        let (mut es, mut cs) = (Vec::new(), Vec::new());
        for c in clauses {
            match c {
                Clause::Node { name, alts } => {
                    let i = self.index[name];
                    // A merged node gets its merged clause once, at its first clause.
                    let merged_alts = match merged.get_mut(name) {
                        Some(m) => match m.take() {
                            Some(m) => Some(m),
                            None => continue,
                        },
                        None => None,
                    };
                    let alts = merged_alts.as_ref().unwrap_or(alts);
                    let alts: Vec<CFs> = alts.iter().map(|fs| self.node_fs(fs)).collect();
                    if i < from {
                        cs.push(self.checks.len());
                        self.checks.push(CCheck::NodeFs { node: i, alts });
                    } else {
                        self.nodes[i].clauses.push(alts);
                    }
                }
                Clause::Edge {
                    name,
                    src,
                    tgt,
                    spec,
                } => {
                    let ok = self.edge_ok(spec);
                    let e = CEdge {
                        name: name.clone(),
                        src: src.as_ref().map(|n| self.index[n]),
                        tgt: tgt.as_ref().map(|n| self.index[n]),
                        ok,
                    };
                    es.push(self.edges.len());
                    self.edges.push(e);
                }
                _ => {}
            }
        }
        // Edge names next, so constraints can refer to edges named later in the item.
        for &e in &es {
            if let (Some(name), Some(_), Some(_)) =
                (&self.edges[e].name, self.edges[e].src, self.edges[e].tgt)
            {
                self.edge_index.insert(name.clone(), e);
            }
        }
        for c in clauses {
            match c {
                Clause::Node { .. } | Clause::Edge { .. } => {}
                Clause::Dominance { src, tgt } => {
                    let c = CCheck::Dominance {
                        a: self.known(src)?,
                        b: self.known(tgt)?,
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::Order {
                    before,
                    after,
                    kind,
                } => {
                    let node = |n: &str| self.index.get(n).copied();
                    let edge = |n: &str| self.edge_index.get(n).copied();
                    let c = match (node(before), node(after), *kind) {
                        (Some(a), Some(b), _) => CCheck::Order { a, b, kind: *kind },
                        (Some(n), None, Order::Before) => CCheck::NodeInEdge {
                            node: n,
                            edge: self.known_edge(after)?,
                        },
                        (None, _, Order::Before) if edge(before).is_some() => match edge(after) {
                            Some(outer) => CCheck::EdgeInside {
                                inner: edge(before).unwrap(),
                                outer,
                            },
                            None if node(after).is_some() => {
                                return Err(RequestError(
                                    "Operator << cannot be used with \"edge << node\"".into(),
                                ))
                            }
                            None => {
                                return Err(RequestError(format!("Identifier '{after}' not found")))
                            }
                        },
                        _ => {
                            self.known(before)?;
                            self.known(after)?;
                            unreachable!()
                        }
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::Distance { delta, a, b, op, n } => {
                    let c = CCheck::Distance {
                        delta: *delta,
                        a: self.known(a)?,
                        b: self.known(b)?,
                        op: *op,
                        n: *n,
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::EdgeRel { a, b, rel } => {
                    let c = CCheck::EdgeRel {
                        a: self.known_edge(a)?,
                        b: self.known_edge(b)?,
                        rel: *rel,
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::Global { kind, positive } => {
                    cs.push(self.checks.len());
                    self.checks.push(CCheck::Global {
                        kind: *kind,
                        positive: *positive,
                    });
                }
                Clause::MetaTest { feat, test } => {
                    let test = match test {
                        Test::Eq(vs) => MetaTest::Eq(vs.clone()),
                        Test::Ne(vs) => MetaTest::Ne(vs.clone()),
                        Test::ReEq(re) => MetaTest::Re(re.clone(), true),
                        Test::ReNe(re) => MetaTest::Re(re.clone(), false),
                        _ => MetaTest::Present,
                    };
                    cs.push(self.checks.len());
                    self.checks.push(CCheck::MetaTest {
                        feat: feat.clone(),
                        test,
                    });
                }
                Clause::Cmp { lhs, op, rhs } => {
                    let c = CCheck::Cmp {
                        lhs: self.operand(lhs)?,
                        op: *op,
                        rhs: self.operand(rhs)?,
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::Has {
                    node,
                    feat,
                    present,
                } => {
                    let n = self.known(node)?;
                    // `X.__id__` and `X.__out__` are always there; `!X.__out__` tests a feature.
                    let c = if *present && (feat == "__id__" || feat == "__out__") {
                        CCheck::NodeFs {
                            node: n,
                            alts: vec![Vec::new()],
                        }
                    } else {
                        CCheck::Has {
                            node: n,
                            feat: self.corpus.syms.get(feat),
                            present: *present,
                        }
                    };
                    cs.push(self.checks.len());
                    self.checks.push(c);
                }
                Clause::HasMeta { feat, present } => {
                    cs.push(self.checks.len());
                    self.checks.push(CCheck::HasMeta {
                        feat: feat.clone(),
                        present: *present,
                    });
                }
            }
        }
        Ok(Some((es, cs)))
    }
}

/// Orders the search for the pattern's nodes, the way Grew orders it, which sets the order of the
/// matches. Grew scans a node no edge points to, the one with the greatest name first, then
/// follows edge clauses depth first from each node it binds, to targets with the greatest name
/// first. `X < Y` links X and Y both ways for this: Y is the node after X and X the node before
/// Y. A node is never reached through an edge pointing to it: a source no other edge leads to
/// is scanned on its own, and so is a node in a `<` clause that nothing reaches. Edge clauses
/// between bound nodes and other checks run as soon as they can.
fn pattern_plan(b: &Builder, n: usize, edges: &[usize], checks: &[usize]) -> Plan {
    // (from, to, to comes right after from) for each `X < Y`, both ways.
    let mut links: Vec<(usize, usize, bool)> = Vec::new();
    for &c in checks {
        if let CCheck::Order {
            a,
            b: y,
            kind: Order::Immediate,
        } = b.checks[c]
        {
            if a != y {
                links.push((a, y, true));
                links.push((y, a, false));
            }
        }
    }
    let pointed: Vec<bool> = (0..n)
        .map(|x| {
            edges
                .iter()
                .any(|&e| b.edges[e].tgt == Some(x) && b.edges[e].src.is_some())
                || links.iter().any(|l| l.1 == x)
        })
        .collect();
    let mut p = Planner {
        b,
        edges,
        checks,
        links,
        bound: vec![false; n],
        steps: Vec::new(),
        edge_done: vec![false; b.edges.len()],
        check_done: vec![false; b.checks.len()],
    };
    p.flush();
    while let Some(start) = {
        let mut free: Vec<usize> = (0..n).filter(|&x| !p.bound[x]).collect();
        free.sort_by(|x, y| p.by_name_desc(*x, *y));
        free.iter()
            .copied()
            .find(|&x| !pointed[x])
            .or_else(|| free.first().copied())
    } {
        p.bound[start] = true;
        p.steps.push(Step::Scan(start));
        p.flush();
        p.visit(start);
    }
    Plan { steps: p.steps }
}

struct Planner<'b, 'c> {
    b: &'b Builder<'c>,
    edges: &'b [usize],
    checks: &'b [usize],
    links: Vec<(usize, usize, bool)>,
    bound: Vec<bool>,
    steps: Vec<Step>,
    edge_done: Vec<bool>,
    check_done: Vec<bool>,
}

impl Planner<'_, '_> {
    /// Greatest name first; among equal names (none in practice), the first declared.
    fn by_name_desc(&self, x: usize, y: usize) -> std::cmp::Ordering {
        self.b.names[y].cmp(&self.b.names[x]).then(x.cmp(&y))
    }

    /// Adds what can be checked now: other constraints, unnamed edge clauses between bound
    /// nodes, and `*` edge clauses. Named edge clauses between bound nodes wait for `visit`,
    /// as their place sets the order of the matches.
    fn flush(&mut self) {
        let b = self.b;
        for &e in self.edges {
            if self.edge_done[e] {
                continue;
            }
            let ce = &b.edges[e];
            match (ce.src, ce.tgt) {
                (Some(s), Some(t)) if self.bound[s] && self.bound[t] && ce.name.is_none() => {
                    self.steps.push(Step::Between(e));
                    self.edge_done[e] = true;
                }
                (None, Some(x)) | (Some(x), None) if self.bound[x] => {
                    self.steps.push(Step::Star(e));
                    self.edge_done[e] = true;
                }
                _ => {}
            }
        }
        for &c in self.checks {
            if !self.check_done[c]
                && b.checks[c].nodes().iter().all(|&x| self.bound[x])
                && b.checks[c].edges().iter().all(|&e| self.edge_done[e])
            {
                self.steps.push(Step::Check(c));
                self.check_done[c] = true;
            }
        }
    }

    /// Goes through the edge clauses and `<` links leaving the bound node `x`: to targets with
    /// the greatest name first, edges before links, edge names greatest first. An unbound
    /// target is bound and visited before the next one.
    fn visit(&mut self, x: usize) {
        let b = self.b;
        let mut out: Vec<(usize, Result<usize, bool>)> = self
            .edges
            .iter()
            .copied()
            .filter(|&e| b.edges[e].src == Some(x) && b.edges[e].tgt.is_some())
            .map(|e| (b.edges[e].tgt.unwrap(), Ok(e)))
            .collect();
        out.extend(
            self.links
                .iter()
                .filter(|l| l.0 == x)
                .map(|l| (l.1, Err(l.2))),
        );
        let ename = |h: &Result<usize, bool>| h.ok().and_then(|e| b.edges[e].name.as_ref());
        out.sort_by(|p, q| {
            self.by_name_desc(p.0, q.0)
                .then(p.1.is_err().cmp(&q.1.is_err()))
                .then(ename(&q.1).cmp(&ename(&p.1)))
        });
        for (t, how) in out {
            match how {
                Ok(e) if self.edge_done[e] => {}
                Ok(e) if self.bound[t] => {
                    self.edge_done[e] = true;
                    self.steps.push(Step::Between(e));
                    self.flush();
                }
                Ok(e) => {
                    self.edge_done[e] = true;
                    self.bound[t] = true;
                    self.steps.push(Step::Out(e));
                    self.flush();
                    self.visit(t);
                }
                Err(_) if self.bound[t] => {}
                Err(after) => {
                    self.bound[t] = true;
                    self.steps.push(Step::Next(x, t, after));
                    self.flush();
                    self.visit(t);
                }
            }
        }
    }
}

/// Orders the search for the nodes `from..to` of a `with` or `without` item, given that nodes
/// below `from` are bound. Only whether a match exists counts, so the order is free.
fn make_plan(b: &Builder, from: usize, to: usize, edges: &[usize], checks: &[usize]) -> Plan {
    let mut bound: Vec<bool> = (0..to).map(|i| i < from).collect();
    let mut steps = Vec::new();
    // Edge clauses of earlier items are bound already.
    let mut edge_done: Vec<bool> = (0..b.edges.len()).map(|e| !edges.contains(&e)).collect();
    let mut check_done = vec![false; b.checks.len()];

    // Union-find groups of unbound nodes linked by edge clauses.
    let mut parent: Vec<usize> = (0..to).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut x = x;
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    for &e in edges {
        if let (Some(s), Some(t)) = (b.edges[e].src, b.edges[e].tgt) {
            if s >= from && t >= from {
                let (rs, rt) = (find(&mut parent, s), find(&mut parent, t));
                parent[rs.max(rt)] = rs.min(rt);
            }
        }
    }

    let flush = |bound: &Vec<bool>,
                 steps: &mut Vec<Step>,
                 edge_done: &mut Vec<bool>,
                 check_done: &mut Vec<bool>| {
        for &e in edges {
            if edge_done[e] {
                continue;
            }
            let ce = &b.edges[e];
            match (ce.src, ce.tgt) {
                (Some(s), Some(t)) if bound[s] && bound[t] => {
                    steps.push(Step::Between(e));
                    edge_done[e] = true;
                }
                (None, Some(n)) | (Some(n), None) if bound[n] => {
                    steps.push(Step::Star(e));
                    edge_done[e] = true;
                }
                _ => {}
            }
        }
        for &c in checks {
            if !check_done[c]
                && b.checks[c].nodes().iter().all(|&n| bound[n])
                && b.checks[c].edges().iter().all(|&e| edge_done[e])
            {
                steps.push(Step::Check(c));
                check_done[c] = true;
            }
        }
    };
    flush(&bound, &mut steps, &mut edge_done, &mut check_done);

    // Groups, by their first node, last first.
    let mut roots: Vec<usize> = Vec::new();
    for n in from..to {
        let r = find(&mut parent, n);
        if !roots.contains(&r) {
            roots.push(r);
        }
    }
    roots.reverse();
    for r in roots {
        let members: Vec<usize> = (from..to).filter(|&n| find(&mut parent, n) == r).collect();
        let pointed: Vec<usize> = edges
            .iter()
            .filter_map(|&e| match (b.edges[e].src, b.edges[e].tgt) {
                (Some(s), Some(t)) if s >= from && members.contains(&t) && s != t => Some(t),
                _ => None,
            })
            .collect();
        let start = members
            .iter()
            .copied()
            .find(|n| !pointed.contains(n))
            .unwrap_or(members[0]);
        loop {
            if members.iter().all(|&n| bound[n]) {
                break;
            }
            let mut next = None;
            for &e in edges {
                if edge_done[e] {
                    continue;
                }
                if let (Some(s), Some(t)) = (b.edges[e].src, b.edges[e].tgt) {
                    if bound[s] && !bound[t] && members.contains(&t) {
                        next = Some((e, Step::Out(e), t));
                        break;
                    }
                }
            }
            if next.is_none() {
                for &e in edges {
                    if edge_done[e] {
                        continue;
                    }
                    if let (Some(s), Some(t)) = (b.edges[e].src, b.edges[e].tgt) {
                        if bound[t] && !bound[s] && members.contains(&s) {
                            next = Some((e, Step::In(e), s));
                            break;
                        }
                    }
                }
            }
            match next {
                Some((e, step, n)) => {
                    edge_done[e] = true;
                    bound[n] = true;
                    steps.push(step);
                }
                None => {
                    let n = if bound[start] {
                        members.iter().copied().find(|&n| !bound[n]).unwrap()
                    } else {
                        start
                    };
                    bound[n] = true;
                    steps.push(Step::Scan(n));
                }
            }
            flush(&bound, &mut steps, &mut edge_done, &mut check_done);
        }
    }
    Plan { steps }
}

impl Request {
    pub fn parse(corpus: &Corpus, text: &str) -> Result<Request, RequestError> {
        let items = query::parse(text)?;
        Request::compile(corpus, &items)
    }

    pub fn compile(corpus: &Corpus, items: &[Item]) -> Result<Request, RequestError> {
        let mut b = Builder {
            corpus,
            names: Vec::new(),
            index: HashMap::new(),
            edge_index: HashMap::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
            checks: Vec::new(),
        };
        let all: Vec<Clause> = items
            .iter()
            .filter(|i| i.kind == ItemKind::Pattern)
            .flat_map(|i| i.clauses.iter().cloned())
            .collect();
        let (pe, pc) = b.add(&all, "`pattern` clauses")?.unwrap();
        let n_pos = b.names.len();
        let plan = pattern_plan(&b, n_pos, &pe, &pc);
        // Named edges by name, greatest first, as Grew lists them.
        let mut named_edges: Vec<usize> = pe
            .iter()
            .copied()
            .filter(|&e| b.edges[e].name.is_some())
            .collect();
        named_edges.sort_by(|&x, &y| b.edges[y].name.cmp(&b.edges[x].name));

        let mut exts = Vec::new();
        let n_pos_edges = b.edges.len();
        let (mut n_with, mut n_without) = (0, 0);
        let mut whether = Vec::new();
        for item in items.iter().filter(|i| i.kind != ItemKind::Pattern) {
            let what = if item.kind == ItemKind::Whether {
                "clustering key".to_string()
            } else if item.kind == ItemKind::With {
                n_with += 1;
                format!("`with` clause number {n_with}")
            } else {
                n_without += 1;
                format!("`without` clause number {n_without}")
            };
            let from = b.names.len();
            let Some((es, cs)) = b.add(&item.clauses, &what)? else {
                // Grew skips a `without` item that can't be satisfied.
                b.index.retain(|_, i| *i < n_pos);
                b.edge_index.retain(|_, e| *e < n_pos_edges);
                continue;
            };
            let plan = make_plan(&b, from, b.names.len(), &es, &cs);
            if item.kind == ItemKind::Whether {
                whether.push(exts.len());
            }
            exts.push(Ext {
                kind: item.kind,
                plan,
            });
            // Each `with`/`without` item sees the pattern's names, not another item's.
            b.index.retain(|_, i| *i < n_pos);
            b.edge_index.retain(|_, e| *e < n_pos_edges);
        }

        let candidates = candidate_sentences(corpus, &b.nodes[..n_pos]);
        let mut out_order: Vec<usize> = (0..n_pos).collect();
        out_order.sort_by(|&x, &y| b.names[y].cmp(&b.names[x]));
        Ok(Request {
            names: b.names,
            n_pos,
            nodes: b.nodes,
            edges: b.edges,
            checks: b.checks,
            plan,
            exts,
            candidates,
            out_order,
            named_edges,
            whether,
        })
    }

    pub fn node_names(&self) -> &[String] {
        &self.names[..self.n_pos]
    }

    /// Pattern node indexes in output order (by name, descending).
    pub fn output_order(&self) -> &[usize] {
        &self.out_order
    }

    pub fn edge_name(&self, e: usize) -> &str {
        self.edges[e].name.as_deref().unwrap_or("")
    }

    /// The pattern's named edge clause called `name`.
    pub(crate) fn named_edge(&self, name: &str) -> Option<usize> {
        self.named_edges
            .iter()
            .copied()
            .find(|&e| self.edges[e].name.as_deref() == Some(name))
    }

    /// The pattern node called `name`.
    pub(crate) fn pattern_node(&self, name: &str) -> Option<usize> {
        self.names[..self.n_pos].iter().position(|n| n == name)
    }
}

/// Sentences that can hold a match: for the most selective `feature=value` test of a pattern
/// node, the sentences with a node that passes it.
fn candidate_sentences(corpus: &Corpus, nodes: &[CNode]) -> Option<Vec<u32>> {
    let mut best: Option<Vec<u32>> = None;
    for n in nodes {
        for clause in &n.clauses {
            if clause.len() != 1 {
                continue;
            }
            for f in &clause[0] {
                let list = match (&f.test, f.name) {
                    (CTest::Never, _) => Some(Vec::new()),
                    (CTest::Eq(vs), Some(name)) => {
                        let mut all: Vec<u32> = Vec::new();
                        for v in vs {
                            if let Some(l) = corpus.index.get(&(name, *v)) {
                                all.extend_from_slice(l);
                            }
                        }
                        if vs.len() > 1 {
                            all.sort_unstable();
                            all.dedup();
                        }
                        Some(all)
                    }
                    _ => None,
                };
                if let Some(l) = list {
                    if best.as_ref().is_none_or(|b| l.len() < b.len()) {
                        best = Some(l);
                    }
                }
            }
        }
    }
    best
}

fn num_cmp(x: f64, op: CmpOp, y: f64) -> bool {
    match op {
        CmpOp::Eq => x == y,
        CmpOp::Ne => x != y,
        CmpOp::Lt => x < y,
        CmpOp::Le => x <= y,
        CmpOp::Gt => x > y,
        CmpOp::Ge => x >= y,
    }
}

pub(crate) struct State<'a> {
    corpus: &'a Corpus,
    req: &'a Request,
    pub(crate) sent: &'a Sentence,
    pub(crate) asg: Vec<u32>,
    /// Bound graph edge per edge clause: (source, label, target).
    pub(crate) edge_asg: Vec<(u32, u32, u32)>,
    /// Set when a check fails the way Grew reports as an error; the search stops.
    error: std::cell::RefCell<Option<String>>,
}

impl<'a> State<'a> {
    fn test_fs(&self, fs: &CFs, pos: u32) -> bool {
        let node = &self.sent.nodes[pos as usize];
        fs.iter().all(|f| {
            let v = f.name.and_then(|n| node.get(n));
            match &f.test {
                CTest::Never => false,
                CTest::Always => true,
                CTest::Present => v.is_some(),
                CTest::Absent => v.is_none(),
                CTest::Eq(vs) => v.is_some_and(|v| vs.contains(&v)),
                CTest::Ne(vs) => v.is_some_and(|v| !vs.contains(&v)),
                CTest::Re(re, positive, cache) => match v {
                    None => false,
                    Some(v) => {
                        let c = &cache[v as usize];
                        let hit = match c.load(Relaxed) {
                            1 => true,
                            2 => false,
                            _ => {
                                let r = re.full_match(self.corpus.syms.resolve(v));
                                c.store(if r { 1 } else { 2 }, Relaxed);
                                r
                            }
                        };
                        hit == *positive
                    }
                },
                CTest::Num(op, n) => v
                    .and_then(|v| self.corpus.syms.resolve(v).parse::<f64>().ok())
                    .is_some_and(|x| num_cmp(x, *op, *n)),
            }
        })
    }

    fn node_ok(&self, i: usize, pos: u32) -> bool {
        let n = &self.req.nodes[i];
        if n.injective
            && self
                .asg
                .iter()
                .enumerate()
                .any(|(j, &p)| p == pos && j != i && self.req.nodes[j].injective)
        {
            return false;
        }
        n.clauses
            .iter()
            .all(|alts| alts.iter().any(|fs| self.test_fs(fs, pos)))
    }

    fn value(&self, o: &COperand) -> Option<String> {
        let edge = |e: &usize| self.edge_asg[*e];
        match o {
            COperand::Feat(n, f, _) => {
                let pos = self.asg[*n];
                f.and_then(|f| self.sent.nodes[pos as usize].get(f))
                    .map(|v| self.corpus.syms.resolve(v).to_string())
            }
            COperand::NodeId(n) => Some(self.asg[*n].to_string()),
            COperand::NodeOut(n) => Some(self.sent.out[self.asg[*n] as usize].len().to_string()),
            COperand::EdgeLabel(e) => Some(self.corpus.labels[edge(e).1 as usize].compact.clone()),
            COperand::EdgeLength(e) => {
                let (s, _, t) = edge(e);
                Some(s.abs_diff(t).to_string())
            }
            COperand::EdgeDelta(e) => {
                let (s, _, t) = edge(e);
                Some((t as i64 - s as i64).to_string())
            }
            COperand::EdgeFeat(e, f) => self.corpus.labels[edge(e).1 as usize]
                .get(f)
                .map(str::to_string),
            COperand::Meta(k) => self
                .sent
                .meta
                .iter()
                .rfind(|(m, _)| m == k)
                .map(|(_, v)| v.clone()),
            COperand::Str(s) => Some(s.clone()),
            COperand::Num(n) => Some(n.to_string()),
            COperand::Re(_) => None,
        }
    }

    /// The number a value stands for. A feature that isn't numeric is an error, as in Grew.
    fn number(&self, o: &COperand, v: &str) -> Option<f64> {
        let n = v.parse::<f64>().ok().filter(|n| n.is_finite());
        if n.is_none() {
            let name = match o {
                COperand::Feat(_, _, f) => f.clone(),
                COperand::EdgeFeat(_, f) => f.clone(),
                COperand::Meta(k) => k.clone(),
                _ => "?".to_string(),
            };
            self.error.borrow_mut().get_or_insert_with(|| {
                format!("The feature `{name}` must be numeric, it cannot be associated with value: `{v}`")
            });
        }
        n
    }

    /// Ends of a bound named edge, lowest position first.
    fn span(&self, e: usize) -> (u32, u32) {
        let (s, _, t) = self.edge_asg[e];
        (s.min(t), s.max(t))
    }

    fn global(&self, kind: GlobalKind) -> bool {
        let n = self.sent.nodes.len();
        let labels = &self.corpus.labels;
        // Only basic edges count.
        let basic = |x: usize| {
            self.sent.out[x]
                .iter()
                .filter(|e| !labels[e.label as usize].enhanced)
        };
        let cyclic = || {
            // 0 unseen, 1 on the stack, 2 done.
            let mut state = vec![0u8; n];
            for root in 0..n {
                if state[root] != 0 {
                    continue;
                }
                let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
                state[root] = 1;
                while let Some(&mut (x, ref mut i)) = stack.last_mut() {
                    match basic(x).nth(*i) {
                        Some(e) => {
                            *i += 1;
                            let y = e.node as usize;
                            match state[y] {
                                1 => return true,
                                0 => {
                                    state[y] = 1;
                                    stack.push((y, 0));
                                }
                                _ => {}
                            }
                        }
                        None => {
                            state[x] = 2;
                            stack.pop();
                        }
                    }
                }
            }
            false
        };
        let incoming = || {
            let mut inc = vec![0usize; n];
            for x in 0..n {
                for e in basic(x) {
                    inc[e.node as usize] += 1;
                }
            }
            inc
        };
        match kind {
            GlobalKind::Cyclic => cyclic(),
            GlobalKind::Forest => !cyclic() && incoming().iter().all(|&c| c <= 1),
            GlobalKind::Tree => {
                let inc = incoming();
                !cyclic()
                    && inc.iter().all(|&c| c <= 1)
                    && inc.iter().filter(|&&c| c == 0).count() == 1
            }
            GlobalKind::Projective => {
                let mut links: Vec<(u32, u32)> = Vec::new();
                for x in 0..n {
                    for e in basic(x) {
                        let (a, b) = (x as u32, e.node);
                        links.push((a.min(b), a.max(b)));
                    }
                }
                !links
                    .iter()
                    .any(|&(a, c)| links.iter().any(|&(b, d)| a < b && b < c && c < d))
            }
        }
    }

    fn check(&self, c: &CCheck) -> bool {
        match c {
            CCheck::Global { kind, positive } => self.global(*kind) == *positive,
            CCheck::MetaTest { feat, test } => {
                let v = self
                    .sent
                    .meta
                    .iter()
                    .rfind(|(k, _)| k == feat)
                    .map(|(_, v)| v);
                match (test, v) {
                    (_, None) => false,
                    (MetaTest::Eq(vs), Some(v)) => vs.contains(v),
                    (MetaTest::Ne(vs), Some(v)) => !vs.contains(v),
                    (MetaTest::Re(re, positive), Some(v)) => re.full_match(v) == *positive,
                    (MetaTest::Present, Some(_)) => true,
                }
            }
            CCheck::Distance { delta, a, b, op, n } => {
                let d = self.asg[*b] as i64 - self.asg[*a] as i64;
                let d = if *delta { d } else { d.abs() };
                num_cmp(d as f64, *op, *n as f64)
            }
            CCheck::EdgeInside { inner, outer } => {
                let ((a, b), (c, d)) = (self.span(*inner), self.span(*outer));
                c <= a && b <= d && (a, b) != (c, d)
            }
            CCheck::EdgeRel { a, b, rel } => {
                let ((a1, b1), (a2, b2)) = (self.span(*a), self.span(*b));
                match rel {
                    EdgeRel::Cross => {
                        (a1 < a2 && a2 < b1 && b1 < b2) || (a2 < a1 && a1 < b2 && b2 < b1)
                    }
                    EdgeRel::Disjoint => b1 <= a2 || b2 <= a1,
                }
            }
            CCheck::NodeInEdge { node, edge } => {
                let (a, b) = self.span(*edge);
                let p = self.asg[*node];
                a < p && p < b
            }
            CCheck::Order { a, b, kind } => {
                let (pa, pb) = (self.asg[*a], self.asg[*b]);
                match kind {
                    Order::Immediate => pa + 1 == pb,
                    Order::Before => pa < pb,
                }
            }
            CCheck::Dominance { a, b } => {
                let (from, to) = (self.asg[*a], self.asg[*b]);
                let mut seen = vec![false; self.sent.nodes.len()];
                let mut stack = vec![from];
                while let Some(x) = stack.pop() {
                    for e in &self.sent.out[x as usize] {
                        if e.node == to {
                            return true;
                        }
                        if !seen[e.node as usize] {
                            seen[e.node as usize] = true;
                            stack.push(e.node);
                        }
                    }
                }
                false
            }
            CCheck::Has {
                node,
                feat,
                present,
            } => {
                let pos = self.asg[*node];
                feat.and_then(|f| self.sent.nodes[pos as usize].get(f))
                    .is_some()
                    == *present
            }
            CCheck::NodeFs { node, alts } => {
                let pos = self.asg[*node];
                alts.iter().any(|fs| self.test_fs(fs, pos))
            }
            CCheck::HasMeta { feat, present } => {
                self.sent.meta.iter().any(|(k, _)| k == feat) == *present
            }
            CCheck::Cmp { lhs, op, rhs } => {
                let l = match self.value(lhs) {
                    Some(l) => l,
                    None => return false,
                };
                if let COperand::Re(re) = rhs {
                    let m = re.full_match(&l);
                    return match op {
                        CmpOp::Eq => m,
                        CmpOp::Ne => !m,
                        _ => false,
                    };
                }
                let r = match self.value(rhs) {
                    Some(r) => r,
                    None => return false,
                };
                match op {
                    CmpOp::Eq => l == r,
                    CmpOp::Ne => l != r,
                    _ => match (self.number(lhs, &l), self.number(rhs, &r)) {
                        (Some(x), Some(y)) => num_cmp(x, *op, y),
                        _ => false,
                    },
                }
            }
        }
    }

    /// Runs `plan` from step `k`; calls `emit` on each complete assignment. Returns false to stop.
    fn run(
        &mut self,
        steps: &[Step],
        k: usize,
        emit: &mut dyn FnMut(&mut State<'a>) -> bool,
    ) -> bool {
        let Some(step) = steps.get(k) else {
            return emit(self);
        };
        let req: &'a Request = self.req;
        let sent: &'a Sentence = self.sent;
        match *step {
            Step::Scan(i) => {
                for pos in 0..self.sent.nodes.len() as u32 {
                    if self.node_ok(i, pos) {
                        self.asg[i] = pos;
                        let go = self.run(steps, k + 1, emit);
                        self.asg[i] = UNBOUND;
                        if !go {
                            return false;
                        }
                    }
                }
                true
            }
            Step::Out(e) | Step::In(e) => {
                let ce = &req.edges[e];
                let (s, t) = (ce.src.unwrap(), ce.tgt.unwrap());
                let out = matches!(step, Step::Out(_));
                let (from, to) = if out { (s, t) } else { (t, s) };
                let fp = self.asg[from];
                let list = if out {
                    &sent.out[fp as usize]
                } else {
                    &sent.inc[fp as usize]
                };
                for edge in list.iter() {
                    if !ce.ok[edge.label as usize] || !self.node_ok(to, edge.node) {
                        continue;
                    }
                    self.asg[to] = edge.node;
                    self.edge_asg[e] = if out {
                        (fp, edge.label, edge.node)
                    } else {
                        (edge.node, edge.label, fp)
                    };
                    let go = self.run(steps, k + 1, emit);
                    self.asg[to] = UNBOUND;
                    if !go {
                        return false;
                    }
                }
                true
            }
            Step::Between(e) => {
                let ce = &req.edges[e];
                let (sp, tp) = (self.asg[ce.src.unwrap()], self.asg[ce.tgt.unwrap()]);
                let mut found = false;
                // Grew tries parallel edges for a check last first.
                for edge in sent.out[sp as usize].iter().rev() {
                    if edge.node == tp && ce.ok[edge.label as usize] {
                        found = true;
                        if ce.name.is_none() {
                            break;
                        }
                        self.edge_asg[e] = (sp, edge.label, tp);
                        if !self.run(steps, k + 1, emit) {
                            return false;
                        }
                    }
                }
                if found && ce.name.is_none() {
                    return self.run(steps, k + 1, emit);
                }
                true
            }
            Step::Next(from, to, after) => {
                let p = self.asg[from] as i64 + if after { 1 } else { -1 };
                if p < 0 || p >= self.sent.nodes.len() as i64 || !self.node_ok(to, p as u32) {
                    return true;
                }
                self.asg[to] = p as u32;
                let go = self.run(steps, k + 1, emit);
                self.asg[to] = UNBOUND;
                go
            }
            Step::Star(e) => {
                let ce = &req.edges[e];
                let found = match (ce.src, ce.tgt) {
                    (Some(s), None) => sent.out[self.asg[s] as usize]
                        .iter()
                        .any(|x| ce.ok[x.label as usize]),
                    (None, Some(t)) => sent.inc[self.asg[t] as usize]
                        .iter()
                        .any(|x| ce.ok[x.label as usize]),
                    _ => false,
                };
                !found || self.run(steps, k + 1, emit)
            }
            Step::Check(c) => {
                if self.check(&req.checks[c]) {
                    self.run(steps, k + 1, emit)
                } else {
                    self.error.borrow().is_none()
                }
            }
        }
    }

    pub(crate) fn corpus(&self) -> &'a Corpus {
        self.corpus
    }

    /// Whether clustering key number `i` (a `{...}` key) holds for the current match.
    pub(crate) fn whether(&mut self, i: usize) -> bool {
        let req = self.req;
        let ext = &req.exts[req.whether[i]];
        let mut found = false;
        self.run(&ext.plan.steps, 0, &mut |_| {
            found = true;
            false
        });
        for a in self.asg[req.n_pos..].iter_mut() {
            *a = UNBOUND;
        }
        found
    }

    fn filters_pass(&mut self) -> bool {
        let req = self.req;
        for ext in req.exts.iter().filter(|x| x.kind != ItemKind::Whether) {
            let mut found = false;
            self.run(&ext.plan.steps, 0, &mut |_| {
                found = true;
                false
            });
            for a in self.asg[req.n_pos..].iter_mut() {
                *a = UNBOUND;
            }
            if self.error.borrow().is_some() {
                return false;
            }
            let keep = match ext.kind {
                ItemKind::Without => !found,
                _ => found,
            };
            if !keep {
                return false;
            }
        }
        true
    }
}

impl Request {
    fn sentence_order(&self, corpus: &Corpus) -> Vec<u32> {
        // Grew reports sentences last first.
        match &self.candidates {
            Some(c) => c.iter().rev().copied().collect(),
            None => (0..corpus.sentences.len() as u32).rev().collect(),
        }
    }

    /// Calls `f` on each match, sentence by sentence in Grew's order, until it returns false.
    pub(crate) fn visit(
        &self,
        corpus: &Corpus,
        f: &mut dyn FnMut(u32, &mut State) -> bool,
    ) -> Result<(), RequestError> {
        self.visit_sentences(corpus, &self.sentence_order(corpus), f)
    }

    /// Sentences that can hold a match, first to last.
    pub(crate) fn sentences_forward(&self, corpus: &Corpus) -> Vec<u32> {
        let mut v = self.sentence_order(corpus);
        v.reverse();
        v
    }

    pub(crate) fn visit_sentences(
        &self,
        corpus: &Corpus,
        sents: &[u32],
        f: &mut dyn FnMut(u32, &mut State) -> bool,
    ) -> Result<(), RequestError> {
        for &sent in sents {
            let mut st = State {
                corpus,
                req: self,
                sent: &corpus.sentences[sent as usize],
                asg: vec![UNBOUND; self.names.len()],
                edge_asg: vec![(0, 0, 0); self.edges.len()],
                error: Default::default(),
            };
            let go = st.run(&self.plan.steps, 0, &mut |st| {
                if !st.filters_pass() {
                    return st.error.borrow().is_none();
                }
                f(sent, st)
            });
            if let Some(e) = st.error.take() {
                return Err(RequestError(e));
            }
            if !go {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn to_match(&self, sent: u32, st: &State) -> Match {
        Match {
            sent,
            nodes: st.asg[..self.n_pos].to_vec(),
            edges: self
                .named_edges
                .iter()
                .map(|&e| {
                    let (s, l, t) = st.edge_asg[e];
                    (e, s, l, t)
                })
                .collect(),
        }
    }

    /// Every match, sentences last first, as Grew gives them. Fails where Grew fails while
    /// matching, such as `X.f > 3` meeting a value of `f` that isn't a number.
    pub fn search(&self, corpus: &Corpus) -> Result<Vec<Match>, RequestError> {
        let mut out = Vec::new();
        self.visit(corpus, &mut |sent, st| {
            out.push(self.to_match(sent, st));
            true
        })?;
        Ok(out)
    }

    pub fn count(&self, corpus: &Corpus) -> Result<usize, RequestError> {
        let mut n = 0;
        self.visit(corpus, &mut |_, _| {
            n += 1;
            true
        })?;
        Ok(n)
    }
}
