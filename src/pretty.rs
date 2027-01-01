//! JSON printed the way the `grew` command prints it (yojson's pretty layout): a list or object
//! stays on one line when it fits in 80 columns, and otherwise gets one member per line,
//! indented by 2.

use crate::corpus::Corpus;
use crate::json::escape;
use crate::matcher::{Match, Request};

#[derive(Debug, Clone)]
pub enum J {
    Str(String),
    Num(usize),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}

// yojson breaks a line that would pass 77 columns.
const WIDTH: usize = 77;

fn compact(j: &J, out: &mut String) {
    match j {
        J::Str(s) => escape(out, s),
        J::Num(n) => out.push_str(&n.to_string()),
        J::Arr(v) if v.is_empty() => out.push_str("[]"),
        J::Obj(v) if v.is_empty() => out.push_str("{}"),
        J::Arr(v) => {
            out.push_str("[ ");
            for (i, x) in v.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                compact(x, out);
            }
            out.push_str(" ]");
        }
        J::Obj(v) => {
            out.push_str("{ ");
            for (i, (k, x)) in v.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                escape(out, k);
                out.push_str(": ");
                compact(x, out);
            }
            out.push_str(" }");
        }
    }
}

/// Prints `j` starting at column `col`, with `indent` as the indentation of its line. A
/// trailing comma doesn't count toward the width, and width is in characters.
fn layout(j: &J, col: usize, indent: usize, out: &mut String) {
    let mut flat = String::new();
    compact(j, &mut flat);
    if col + flat.chars().count() <= WIDTH || matches!(j, J::Str(_) | J::Num(_)) {
        out.push_str(&flat);
        return;
    }
    let pad = " ".repeat(indent + 2);
    match j {
        J::Arr(v) => {
            out.push_str("[\n");
            for (i, x) in v.iter().enumerate() {
                out.push_str(&pad);
                let last = i + 1 == v.len();
                layout(x, indent + 2, indent + 2, out);
                out.push_str(if last { "\n" } else { ",\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        J::Obj(v) => {
            out.push_str("{\n");
            for (i, (k, x)) in v.iter().enumerate() {
                out.push_str(&pad);
                let mut key = String::new();
                escape(&mut key, k);
                key.push_str(": ");
                out.push_str(&key);
                let last = i + 1 == v.len();
                let c = indent + 2 + key.chars().count();
                layout(x, c, indent + 2, out);
                out.push_str(if last { "\n" } else { ",\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
        _ => unreachable!(),
    }
}

pub fn to_string(j: &J) -> String {
    let mut out = String::new();
    layout(j, 0, 0, &mut out);
    out
}

fn label_value(corpus: &Corpus, label: u32) -> J {
    let l = &corpus.labels[label as usize];
    if l.is_plain(corpus.config) {
        J::Str(l.feats[0].1.clone())
    } else {
        J::Obj(
            l.feats
                .iter()
                .map(|(k, v)| (k.clone(), J::Str(v.clone())))
                .collect(),
        )
    }
}

/// A match as `{"sent_id": .., "matching": {"nodes": .., "edges": ..}}`.
pub fn match_value(corpus: &Corpus, req: &Request, m: &Match) -> J {
    let s = &corpus.sentences[m.sent as usize];
    let nodes = req
        .output_order()
        .iter()
        .map(|&n| {
            (
                req.node_names()[n].clone(),
                J::Str(s.ids[m.nodes[n] as usize].clone()),
            )
        })
        .collect();
    let mut named: Vec<_> = m.edges.clone();
    named.sort_by(|a, b| req.edge_name(b.0).cmp(req.edge_name(a.0)));
    let edges = named
        .iter()
        .map(|&(e, src, label, tgt)| {
            (
                req.edge_name(e).to_string(),
                J::Obj(vec![
                    ("source".into(), J::Str(s.ids[src as usize].clone())),
                    ("label".into(), label_value(corpus, label)),
                    ("target".into(), J::Str(s.ids[tgt as usize].clone())),
                ]),
            )
        })
        .collect();
    J::Obj(vec![
        ("sent_id".into(), J::Str(s.sent_id.clone())),
        (
            "matching".into(),
            J::Obj(vec![
                ("nodes".into(), J::Obj(nodes)),
                ("edges".into(), J::Obj(edges)),
            ]),
        ),
    ])
}
