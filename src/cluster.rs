//! Clustering keys, as grewpy's `clustering_keys`: each match gets one value per key, and
//! matches are grouped by those values.
//!
//! Keys: `X.f`, `X.f/g` (the first feature that is set), `X.f[gap=10, min=0, max=100]`,
//! `X.f[sep="-", index=1]`, `e.label`, `e.1`, `e.length`, `e.delta`, `meta.f`, `X#Y#Z` (the
//! nodes' order), `X -> Y` and `X <-> Y` (the relation between two nodes), `length(X, Y)`,
//! `delta(X, Y)`, `{ X -[nsubj]-> * }` (`Yes` or `No`) and tuples `(k1, k2)`.

use crate::corpus::Corpus;
use crate::json::label_json_sep;
use crate::matcher::{Match, Request, RequestError, State};
use crate::query::{self, Item, ItemKind};

fn err<T>(msg: impl Into<String>) -> Result<T, RequestError> {
    Err(RequestError(msg.into()))
}

fn undeclared<T>(name: &str) -> Result<T, RequestError> {
    err(format!(
        "The identifier `{name}` is not declared in the positive part of the request"
    ))
}

#[derive(Debug, Clone)]
enum Range {
    Gap {
        gap: f64,
        min: Option<f64>,
        max: Option<f64>,
    },
    Split {
        sep: String,
        index: usize,
    },
}

#[derive(Debug, Clone)]
enum Raw {
    Feat {
        name: String,
        path: Vec<String>,
        range: Option<Range>,
    },
    Order(Vec<String>),
    Rel {
        a: String,
        b: String,
        both: bool,
    },
    Dist {
        delta: bool,
        a: String,
        b: String,
    },
    /// The clauses' index among the `{...}` keys.
    Whether(usize),
    Tuple(Vec<Raw>),
}

#[derive(Debug, Clone)]
enum Key {
    Node {
        node: usize,
        path: Vec<String>,
        range: Option<Range>,
    },
    Edge {
        edge: usize,
        path: Vec<String>,
        range: Option<Range>,
    },
    Meta {
        feat: String,
        range: Option<Range>,
    },
    Order(Vec<(usize, String)>),
    Rel {
        a: usize,
        b: usize,
        both: bool,
    },
    Dist {
        delta: bool,
        a: usize,
        b: usize,
    },
    Whether(usize),
    Tuple(Vec<Key>),
}

/// Splits `s` at top-level `sep` bytes, outside quotes, brackets, braces and parentheses.
fn split_top(s: &str, sep: u8) -> Vec<&str> {
    let b = s.as_bytes();
    let (mut depth, mut quote, mut start) = (0i32, false, 0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                quote = false;
            }
        } else {
            match c {
                b'"' => quote = true,
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth -= 1,
                _ if c == sep && depth == 0 => {
                    out.push(&s[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn ident(s: &str) -> Result<String, RequestError> {
    let s = s.trim();
    if is_ident(s) {
        Ok(s.to_string())
    } else {
        err(format!("Parsing error in key: `{s}`"))
    }
}

fn parse_range(s: &str) -> Result<Range, RequestError> {
    let (mut gap, mut min, mut max, mut sep, mut index) = (None, None, None, None, None);
    for part in split_top(s, b',') {
        let Some((k, v)) = part.split_once('=') else {
            return err(format!("Parsing error in key: `{part}`"));
        };
        let v = v.trim();
        let num = || {
            v.parse::<f64>()
                .map_err(|_| RequestError(format!("Parsing error in key: `{v}`")))
        };
        match k.trim() {
            "gap" => gap = Some(num()?),
            "min" => min = Some(num()?),
            "max" => max = Some(num()?),
            "index" => {
                index = Some(
                    v.parse::<usize>()
                        .map_err(|_| RequestError(format!("Parsing error in key: `{v}`")))?,
                )
            }
            "sep" => match v.strip_prefix('"').and_then(|x| x.strip_suffix('"')) {
                Some(q) => sep = Some(q.to_string()),
                None => return err(format!("Parsing error in key: `{v}`")),
            },
            other => return err(format!("Parsing error in key: `{other}`")),
        }
    }
    match (gap, sep, index) {
        (Some(gap), _, _) => Ok(Range::Gap { gap, min, max }),
        (None, Some(sep), Some(index)) => Ok(Range::Split { sep, index }),
        _ => err("syntax error (!) in keys: `gap` or (`sep` and `index`) parameter is required"),
    }
}

/// Parses one key. `{...}` keys add their clauses to `whether`.
fn parse_raw(text: &str, whether: &mut Vec<Vec<query::Clause>>) -> Result<Raw, RequestError> {
    let t = text.trim();
    if t.starts_with('{') {
        let clauses = query::parse_clauses(t)?;
        whether.push(clauses);
        return Ok(Raw::Whether(whether.len() - 1));
    }
    if let Some(inner) = t.strip_prefix('(').and_then(|x| x.strip_suffix(')')) {
        let parts = split_top(inner, b',')
            .into_iter()
            .map(|p| parse_raw(p, whether))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(Raw::Tuple(parts));
    }
    for (f, delta) in [("length", false), ("delta", true)] {
        if let Some(rest) = t.strip_prefix(f) {
            if let Some(inner) = rest
                .trim_start()
                .strip_prefix('(')
                .and_then(|x| x.strip_suffix(')'))
            {
                let Some((a, b)) = inner.split_once(',') else {
                    return err(format!("Parsing error in key: `{t}`"));
                };
                return Ok(Raw::Dist {
                    delta,
                    a: ident(a)?,
                    b: ident(b)?,
                });
            }
        }
    }
    if t.contains('#') {
        let names = t.split('#').map(ident).collect::<Result<Vec<_>, _>>()?;
        return Ok(Raw::Order(names));
    }
    for (op, both) in [("<->", true), ("->", false)] {
        if let Some((a, b)) = t.split_once(op) {
            return Ok(Raw::Rel {
                a: ident(a)?,
                b: ident(b)?,
                both,
            });
        }
    }
    let (base, range) = match t.find('[') {
        Some(i) if t.ends_with(']') => (&t[..i], Some(parse_range(&t[i + 1..t.len() - 1])?)),
        _ => (t, None),
    };
    let Some((name, path)) = base.split_once('.') else {
        return err(format!(
            "The identifier '{t}' must be a key identifier (with exactly one '.' symbol, like \"X.Number\" for instance)"
        ));
    };
    let path: Vec<String> = path.split('/').map(|p| p.trim().to_string()).collect();
    if path.iter().any(|p| p.is_empty() || p.contains('.')) || !is_ident(name.trim()) {
        return err(format!("Parsing error in key: `{t}`"));
    }
    Ok(Raw::Feat {
        name: name.trim().to_string(),
        path,
        range,
    })
}

fn resolve(req: &Request, raw: &Raw) -> Result<Key, RequestError> {
    let node = |n: &str| req.pattern_node(n).map_or_else(|| undeclared(n), Ok);
    Ok(match raw {
        Raw::Feat { name, path, range } => {
            if name == "meta" {
                if path.len() > 1 {
                    return err("syntax error in key: more then one feat value in global");
                }
                Key::Meta {
                    feat: path[0].clone(),
                    range: range.clone(),
                }
            } else if let Some(n) = req.pattern_node(name) {
                Key::Node {
                    node: n,
                    path: path.clone(),
                    range: range.clone(),
                }
            } else if let Some(e) = req.named_edge(name) {
                Key::Edge {
                    edge: e,
                    path: path.clone(),
                    range: range.clone(),
                }
            } else {
                return undeclared(name);
            }
        }
        Raw::Order(names) => Key::Order(
            names
                .iter()
                .map(|n| Ok((node(n)?, n.clone())))
                .collect::<Result<_, RequestError>>()?,
        ),
        Raw::Rel { a, b, both } => Key::Rel {
            a: node(a)?,
            b: node(b)?,
            both: *both,
        },
        Raw::Dist { delta, a, b } => Key::Dist {
            delta: *delta,
            a: node(a)?,
            b: node(b)?,
        },
        Raw::Whether(i) => Key::Whether(*i),
        Raw::Tuple(parts) => Key::Tuple(
            parts
                .iter()
                .map(|p| resolve(req, p))
                .collect::<Result<_, _>>()?,
        ),
    })
}

const UNDEFINED: &str = "__undefined__";

/// A float the way Grew prints it: `100`, `97.5`, `-20`.
fn num_text(x: f64) -> String {
    format!("{x}")
}

/// Applies a range to a value. `what` names the feature and `on` its node, for errors.
fn ranged(
    v: Option<String>,
    range: &Option<Range>,
    what: &str,
    on: &str,
) -> Result<String, RequestError> {
    let Some(range) = range else {
        return Ok(v.unwrap_or_else(|| UNDEFINED.to_string()));
    };
    match range {
        Range::Gap { gap, min, max } => {
            let Some(v) = v else {
                return err(format!(
                    "Cannot cluster by interval with undefined values. Change the pattern to ensure that `{what}` is always defined on node `{on}`"
                ));
            };
            let Some(x) = v.parse::<f64>().ok().filter(|x| x.is_finite()) else {
                return err(format!(
                    "The feature `{what}` must be numeric, it cannot be associated with value: `{v}`"
                ));
            };
            if let Some(mn) = min.filter(|mn| x < *mn) {
                return Ok(format!("]-∞, {}[", num_text(mn)));
            }
            if let Some(mx) = max.filter(|mx| x >= *mx) {
                return Ok(format!("[{}, +∞[", num_text(mx)));
            }
            let base = min.unwrap_or(0.0);
            let lo = base + ((x - base) / gap).floor() * gap;
            Ok(format!("[{}, {}[", num_text(lo), num_text(lo + gap)))
        }
        Range::Split { sep, index } => {
            let Some(v) = v else {
                return Ok(UNDEFINED.to_string());
            };
            match v.split(sep.as_str()).nth(*index) {
                Some(part) => Ok(part.to_string()),
                None => err(format!(
                    "Cannot extract [sep=\"{sep}\", index={index}] in `{v}`"
                )),
            }
        }
    }
}

/// A request with clustering keys.
pub struct Clustered {
    pub request: Request,
    keys: Vec<Key>,
}

impl Clustered {
    pub fn parse(corpus: &Corpus, text: &str, keys: &[String]) -> Result<Clustered, RequestError> {
        let mut items: Vec<Item> = query::parse(text)?;
        let mut whether = Vec::new();
        let raws = keys
            .iter()
            .map(|k| parse_raw(k, &mut whether))
            .collect::<Result<Vec<_>, _>>()?;
        for clauses in whether {
            items.push(Item {
                kind: ItemKind::Whether,
                clauses,
            });
        }
        let request = Request::compile(corpus, &items)?;
        let keys = raws
            .iter()
            .map(|r| resolve(&request, r))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Clustered { request, keys })
    }

    fn value(&self, key: &Key, st: &mut State, search: bool) -> Result<String, RequestError> {
        let req = &self.request;
        let corpus = st.corpus();
        Ok(match key {
            Key::Node { node, path, range } => {
                let pos = st.asg[*node] as usize;
                let mut v = None;
                for f in path {
                    v = if f == "__out__" && range.is_none() {
                        Some(st.sent.out[pos].len().to_string())
                    } else {
                        corpus
                            .syms
                            .get(f)
                            .and_then(|s| st.sent.nodes[pos].get(s))
                            .map(|v| corpus.syms.resolve(v).to_string())
                    };
                    if v.is_some() {
                        break;
                    }
                }
                ranged(v, range, path.last().unwrap(), &req.node_names()[*node])?
            }
            Key::Edge { edge, path, range } => {
                let (s, l, t) = st.edge_asg[*edge];
                let label = &corpus.labels[l as usize];
                let mut v = None;
                for f in path {
                    v = match f.as_str() {
                        "label" if search => {
                            let mut out = String::new();
                            label_json_sep(&mut out, label, corpus.config, "");
                            Some(out)
                        }
                        "label" => Some(label.compact.clone()),
                        "length" => Some(s.abs_diff(t).to_string()),
                        "delta" => Some((t as i64 - s as i64).to_string()),
                        f => label.get(f).map(str::to_string),
                    };
                    if v.is_some() {
                        break;
                    }
                }
                ranged(v, range, path.last().unwrap(), req.edge_name(*edge))?
            }
            Key::Meta { feat, range } => {
                let v = st
                    .sent
                    .meta
                    .iter()
                    .rfind(|(k, _)| k == feat)
                    .map(|(_, v)| v.clone());
                ranged(v, range, feat, "meta")?
            }
            Key::Order(nodes) => {
                let mut by_pos: Vec<&(usize, String)> = nodes.iter().collect();
                by_pos.sort_by_key(|(n, _)| st.asg[*n]);
                by_pos
                    .iter()
                    .map(|(_, name)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(" << ")
            }
            Key::Rel { a, b, both } => {
                let (pa, pb) = (st.asg[*a], st.asg[*b]);
                let mut found: Vec<String> = st.sent.out[pa as usize]
                    .iter()
                    .filter(|e| e.node == pb)
                    .map(|e| corpus.labels[e.label as usize].compact.clone())
                    .collect();
                if *both {
                    found.extend(
                        st.sent.out[pb as usize]
                            .iter()
                            .filter(|e| e.node == pa)
                            .map(|e| format!("-{}", corpus.labels[e.label as usize].compact)),
                    );
                }
                match found.len() {
                    0 => "__none__".to_string(),
                    1 => found.pop().unwrap(),
                    _ => "__multi__".to_string(),
                }
            }
            Key::Dist { delta, a, b } => {
                let d = st.asg[*b] as i64 - st.asg[*a] as i64;
                if *delta { d } else { d.abs() }.to_string()
            }
            Key::Whether(i) => if st.whether(*i) { "Yes" } else { "No" }.to_string(),
            Key::Tuple(parts) => {
                let mut flat = Vec::new();
                self.flat_values(parts, st, search, &mut flat)?;
                if flat.len() == 1 {
                    flat.pop().unwrap()
                } else {
                    format!("({})", flat.join(","))
                }
            }
        })
    }

    fn flat_values(
        &self,
        parts: &[Key],
        st: &mut State,
        search: bool,
        out: &mut Vec<String>,
    ) -> Result<(), RequestError> {
        for p in parts {
            match p {
                Key::Tuple(inner) => self.flat_values(inner, st, search, out)?,
                k => out.push(self.value(k, st, search)?),
            }
        }
        Ok(())
    }

    fn values(&self, st: &mut State, search: bool) -> Result<Vec<String>, RequestError> {
        self.keys
            .iter()
            .map(|k| self.value(k, st, search))
            .collect()
    }

    /// Every match with its key values, in Grew's order. With `bound`, only the first `bound`
    /// matches Grew finds: Grew goes through sentences first to last and lists its finds
    /// backwards, so these are the last `bound` matches of the full list, from the first
    /// sentences. With `timeout` (seconds), the matches found in that time, the same way.
    pub fn search(
        &self,
        corpus: &Corpus,
        bound: Option<usize>,
        timeout: Option<f64>,
    ) -> Result<Vec<(Vec<String>, Match)>, RequestError> {
        self.search_as(corpus, bound, timeout, true)
    }

    /// As `search`. `json_labels` gives `e.label` values as JSON, as grewpy's search does; the
    /// `grew grep` command gives the compact label.
    pub fn search_as(
        &self,
        corpus: &Corpus,
        bound: Option<usize>,
        timeout: Option<f64>,
        json_labels: bool,
    ) -> Result<Vec<(Vec<String>, Match)>, RequestError> {
        let start = std::time::Instant::now();
        let bound = match (bound, timeout) {
            (None, Some(_)) => Some(usize::MAX),
            _ => bound,
        };
        let req = &self.request;
        let mut failed = None;
        let mut out = Vec::new();
        match bound {
            None => {
                req.visit(corpus, &mut |sent, st| match self.values(st, json_labels) {
                    Ok(v) => {
                        out.push((v, req.to_match(sent, st)));
                        true
                    }
                    Err(e) => {
                        failed = Some(e);
                        false
                    }
                })?;
            }
            Some(k) => {
                for sent in req.sentences_forward(corpus) {
                    if out.len() >= k || timeout.is_some_and(|t| start.elapsed().as_secs_f64() > t)
                    {
                        break;
                    }
                    let mut here = Vec::new();
                    req.visit_sentences(corpus, &[sent], &mut |sent, st| match self
                        .values(st, json_labels)
                    {
                        Ok(v) => {
                            here.push((v, req.to_match(sent, st)));
                            true
                        }
                        Err(e) => {
                            failed = Some(e);
                            false
                        }
                    })?;
                    if failed.is_some() {
                        break;
                    }
                    let take = here.len().min(k - out.len());
                    let tail = here.split_off(here.len() - take);
                    out.extend(tail.into_iter().rev());
                }
                out.reverse();
            }
        }
        match failed {
            Some(e) => Err(e),
            None => Ok(out),
        }
    }

    /// The number of matches for each combination of key values, in order of first match.
    pub fn count(&self, corpus: &Corpus) -> Result<Vec<(Vec<String>, usize)>, RequestError> {
        let req = &self.request;
        let mut failed = None;
        let mut groups: Vec<(Vec<String>, usize)> = Vec::new();
        let mut index: std::collections::HashMap<Vec<String>, usize> = Default::default();
        req.visit(corpus, &mut |_, st| match self.values(st, false) {
            Ok(v) => {
                match index.get(&v) {
                    Some(&i) => groups[i].1 += 1,
                    None => {
                        index.insert(v.clone(), groups.len());
                        groups.push((v, 1));
                    }
                }
                true
            }
            Err(e) => {
                failed = Some(e);
                false
            }
        })?;
        match failed {
            Some(e) => Err(e),
            None => Ok(groups),
        }
    }
}
