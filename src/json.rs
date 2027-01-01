//! Matches as JSON, in the shape grewpy returns:
//! `{"sent_id": "s1", "matching": {"nodes": {"X": "3"}, "edges": {}}}`.

use crate::corpus::{Config, Corpus, Label};
use crate::matcher::{Match, Request};
use std::fmt::Write;

pub fn escape(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A label as grewpy shows it: the bare relation when it is only `1=...`, otherwise its
/// features. `sep` follows each `,` and `:`.
pub fn label_json_sep(out: &mut String, l: &Label, config: Config, sep: &str) {
    if l.is_plain(config) {
        escape(out, &l.feats[0].1);
        return;
    }
    out.push('{');
    for (i, (k, v)) in l.feats.iter().enumerate() {
        if i > 0 {
            out.push(',');
            out.push_str(sep);
        }
        escape(out, k);
        out.push(':');
        out.push_str(sep);
        escape(out, v);
    }
    out.push('}');
}

pub fn label_json(out: &mut String, l: &Label, config: Config) {
    label_json_sep(out, l, config, " ");
}

pub fn match_json(out: &mut String, corpus: &Corpus, req: &Request, m: &Match) {
    let s = &corpus.sentences[m.sent as usize];
    out.push_str("{\"sent_id\": ");
    escape(out, &s.sent_id);
    out.push_str(", \"matching\": {\"nodes\": {");
    for (i, &n) in req.output_order().iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        escape(out, &req.node_names()[n]);
        out.push_str(": ");
        escape(out, &s.ids[m.nodes[n] as usize]);
    }
    out.push_str("}, \"edges\": {");
    for (i, &(e, src, label, tgt)) in m.edges.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        escape(out, req.edge_name(e));
        out.push_str(": {\"source\": ");
        escape(out, &s.ids[src as usize]);
        out.push_str(", \"label\": ");
        label_json(out, &corpus.labels[label as usize], corpus.config);
        out.push_str(", \"target\": ");
        escape(out, &s.ids[tgt as usize]);
        out.push('}');
    }
    out.push_str("}}}");
}

pub fn matches_json(corpus: &Corpus, req: &Request, ms: &[Match]) -> String {
    let mut out = String::from("[");
    for (i, m) in ms.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        match_json(&mut out, corpus, req, m);
    }
    out.push(']');
    out
}
