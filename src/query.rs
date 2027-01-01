//! Parser for Grew requests: `pattern`, `with`, `without` and `global` items holding node, edge,
//! order, distance, edge-position, global and feature-comparison clauses.
//!
//! Names are resolved later: `A << B` is a node order, an edge inside an edge or a node inside an
//! edge depending on what `A` and `B` name, and `e.label` is an edge's label when `e` names an edge.

use crate::strre::StrRegex;
use std::fmt;

#[derive(Debug, Clone)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Pattern,
    With,
    Without,
    /// A clustering key `{...}`: tested on each match like `with`, without filtering.
    Whether,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub kind: ItemKind,
    pub clauses: Vec<Clause>,
}

#[derive(Debug, Clone)]
pub enum Test {
    /// Defined and one of the values.
    Eq(Vec<String>),
    /// Defined and none of the values.
    Ne(Vec<String>),
    ReEq(StrRegex),
    ReNe(StrRegex),
    Present,
    Absent,
    Num(CmpOp, f64),
}

#[derive(Debug, Clone)]
pub struct FeatTest {
    pub name: String,
    pub test: Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone)]
pub enum EdgeSpec {
    Any,
    Labels(Vec<String>),
    NotLabels(Vec<String>),
    Feats(Vec<FeatTest>),
    Re(StrRegex),
}

#[derive(Debug, Clone)]
pub enum Operand {
    Feat(String, String),
    Meta(String),
    Str(String),
    Re(StrRegex),
    Num(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    Immediate,
    Before,
}

/// `is_tree`, `is_forest`, `is_cyclic`, `is_projective`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalKind {
    Tree,
    Forest,
    Cyclic,
    Projective,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeRel {
    /// `e1 >< e2`
    Cross,
    /// `e1 <> e2`
    Disjoint,
}

#[derive(Debug, Clone)]
pub enum Clause {
    /// `X [..]`, or `X [..]|[..]` for a disjunction of feature structures.
    Node {
        name: String,
        alts: Vec<Vec<FeatTest>>,
    },
    /// `e: X -[..]-> Y`. `None` endpoints are `*`.
    Edge {
        name: Option<String>,
        src: Option<String>,
        tgt: Option<String>,
        spec: EdgeSpec,
    },
    /// `X ->> Y`
    Dominance { src: String, tgt: String },
    /// `X < Y`, `X << Y` (with `>`/`>>` normalised).
    Order {
        before: String,
        after: String,
        kind: Order,
    },
    /// `X.f = Y.f`, `X.f <> "v"`, `X.f = re".."`, `X.f > 3`
    Cmp {
        lhs: Operand,
        op: CmpOp,
        rhs: Operand,
    },
    /// `X.f` or `!X.f`
    Has {
        node: String,
        feat: String,
        present: bool,
    },
    /// `meta.f` or `!meta.f`
    HasMeta { feat: String, present: bool },
    /// `global { sent_id = "a"|"b" }`, `global { text = re".." }`
    MetaTest { feat: String, test: Test },
    /// `global.is_tree`, `global.is_not_projective`, ...
    Global { kind: GlobalKind, positive: bool },
    /// `length(X, Y) > 2` (`delta: false`) or `delta(X, Y) = -1`
    Distance {
        delta: bool,
        a: String,
        b: String,
        op: CmpOp,
        n: i64,
    },
    /// `e1 >< e2`, `e1 <> e2`
    EdgeRel { a: String, b: String, rel: EdgeRel },
}

pub fn parse(src: &str) -> Result<Vec<Item>, ParseError> {
    let mut p = P {
        s: src.as_bytes(),
        src,
        i: 0,
    };
    let mut items = Vec::new();
    loop {
        p.ws();
        if p.eof() {
            break;
        }
        let kw = p
            .ident()
            .ok_or_else(|| p.err("expected `pattern`, `with` or `without`"))?;
        let kind = match kw.as_str() {
            "pattern" | "match" => ItemKind::Pattern,
            "with" => ItemKind::With,
            "without" => ItemKind::Without,
            "global" => {
                p.ws();
                p.expect(b'{')?;
                let clauses = p.global_clauses()?;
                items.push(Item {
                    kind: ItemKind::Pattern,
                    clauses,
                });
                continue;
            }
            other => return Err(p.err(&format!("unknown item `{other}`"))),
        };
        p.ws();
        p.expect(b'{')?;
        let clauses = p.clauses()?;
        items.push(Item { kind, clauses });
    }
    Ok(items)
}

fn global_kind(name: &str) -> Option<(GlobalKind, bool)> {
    let (rest, positive) = match name.strip_prefix("is_not_") {
        Some(r) => (r, false),
        None => (name.strip_prefix("is_")?, true),
    };
    let kind = match rest {
        "tree" => GlobalKind::Tree,
        "forest" => GlobalKind::Forest,
        "cyclic" => GlobalKind::Cyclic,
        "projective" => GlobalKind::Projective,
        _ => return None,
    };
    Some((kind, positive))
}

/// A number as Grew's lexer reads it: `3`, `-2`, `0.5`.
fn number(v: &str) -> Option<f64> {
    let digits = v.strip_prefix('-').unwrap_or(v);
    let (int, frac) = match digits.split_once('.') {
        Some((a, b)) => (a, Some(b)),
        None => (digits, None),
    };
    let ok = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    (ok(int) && frac.is_none_or(ok))
        .then(|| v.parse().ok())
        .flatten()
}

/// The clauses of a `with` item written without its keyword: the inside of a `{...}`
/// clustering key.
pub fn parse_clauses(src: &str) -> Result<Vec<Clause>, ParseError> {
    let mut p = P {
        s: src.as_bytes(),
        src,
        i: 0,
    };
    p.ws();
    p.expect(b'{')?;
    let clauses = p.clauses()?;
    p.ws();
    if !p.eof() {
        return Err(p.err("unexpected text after `}`"));
    }
    Ok(clauses)
}

struct P<'a> {
    s: &'a [u8],
    src: &'a str,
    i: usize,
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

fn is_ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

impl<'a> P<'a> {
    fn eof(&self) -> bool {
        self.i >= self.s.len()
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn at(&self, lit: &str) -> bool {
        self.s[self.i..].starts_with(lit.as_bytes())
    }
    fn err(&self, msg: &str) -> ParseError {
        let line = self.src[..self.i.min(self.src.len())].matches('\n').count() + 1;
        ParseError(format!("[line {line}] syntax error: {msg}"))
    }
    fn ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() {
                self.i += 1;
            } else if c == b'%' {
                while let Some(c) = self.peek() {
                    if c == b'\n' {
                        break;
                    }
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }
    fn expect(&mut self, c: u8) -> Result<(), ParseError> {
        self.ws();
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected `{}`", c as char)))
        }
    }
    fn eat(&mut self, lit: &str) -> bool {
        self.ws();
        if self.at(lit) {
            self.i += lit.len();
            true
        } else {
            false
        }
    }
    fn ident(&mut self) -> Option<String> {
        self.ws();
        let start = self.i;
        if !self.peek().is_some_and(is_ident_start) {
            return None;
        }
        while self.peek().is_some_and(is_ident) {
            self.i += 1;
        }
        Some(self.src[start..self.i].to_string())
    }

    /// A quoted string after its opening quote, with `\\` and `\"` unescaped.
    fn string_body(&mut self) -> Result<String, ParseError> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            let c = self.peek().ok_or_else(|| self.err("unterminated string"))?;
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => match self.peek() {
                    Some(b'\\') => {
                        out.push(b'\\');
                        self.i += 1;
                    }
                    Some(b'"') => {
                        out.push(b'"');
                        self.i += 1;
                    }
                    _ => out.push(b'\\'),
                },
                c => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|_| self.err("invalid UTF-8 in string"))
    }

    fn regex(&mut self) -> Result<StrRegex, ParseError> {
        // after `re"`
        let body = self.string_body()?;
        StrRegex::new(&body).map_err(|e| self.err(&e.to_string()))
    }

    /// `/.../` or `/.../i`, after the opening slash.
    fn perl_regex(&mut self) -> Result<StrRegex, ParseError> {
        let start = self.i;
        loop {
            match self.peek() {
                None | Some(b'\n') => return Err(self.err("unterminated /.../ regex")),
                Some(b'\\') => self.i += 2,
                Some(b'/') => break,
                Some(_) => self.i += 1,
            }
        }
        let body = self.src[start..self.i].to_string();
        self.i += 1;
        let icase =
            if self.peek() == Some(b'i') && !self.s.get(self.i + 1).is_some_and(|&c| is_ident(c)) {
                self.i += 1;
                true
            } else {
                false
            };
        StrRegex::perl(&body, icase).map_err(|e| self.err(&e.to_string()))
    }

    /// A regex at the cursor: `re"..."` or `/.../`. None when there is none.
    fn any_regex(&mut self) -> Result<Option<StrRegex>, ParseError> {
        self.ws();
        if self.at("re\"") {
            self.i += 3;
            return self.regex().map(Some);
        }
        if self.peek() == Some(b'/') {
            self.i += 1;
            return self.perl_regex().map(Some);
        }
        Ok(None)
    }

    /// An unquoted value: anything up to a delimiter.
    fn bare(&mut self) -> Option<String> {
        self.ws();
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || b",]|;{}\"=<>!".contains(&c) {
                break;
            }
            self.i += 1;
        }
        (self.i > start).then(|| self.src[start..self.i].to_string())
    }

    /// An unquoted value in a feature structure: ASCII only, as in Grew.
    fn bare_value(&mut self) -> Result<String, ParseError> {
        let v = self.bare().ok_or_else(|| self.err("expected a value"))?;
        if !v.is_ascii() {
            return Err(self.err(&format!("non-ASCII values need quotes: \"{v}\"")));
        }
        self.check_bare(&v)?;
        Ok(v)
    }

    /// Rejects what Grew's lexer doesn't read as one value: `12abc`, and `lex.field`
    /// (a lexicon, which a request can't declare).
    fn check_bare(&self, v: &str) -> Result<(), ParseError> {
        if v.contains(':') {
            return Err(self.err("values with `:` need quotes"));
        }
        let digits = v.strip_prefix('-').unwrap_or(v);
        if digits.starts_with(|c: char| c.is_ascii_digit()) && number(v).is_none() {
            return Err(self.err(&format!("unexpected `{v}`")));
        }
        if let Some((lex, field)) = v.split_once('.') {
            if lex.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && !field.is_empty() {
                return Err(ParseError(format!("Undefined lexicon name \"{lex}\"")));
            }
        }
        Ok(())
    }

    fn value(&mut self) -> Result<String, ParseError> {
        self.ws();
        if self.peek() == Some(b'"') {
            self.i += 1;
            return self.string_body();
        }
        self.bare_value()
    }

    fn values(&mut self) -> Result<Vec<String>, ParseError> {
        let mut out = vec![self.value()?];
        while self.eat("|") {
            out.push(self.value()?);
        }
        Ok(out)
    }

    fn feat_tests(&mut self, close: u8) -> Result<Vec<FeatTest>, ParseError> {
        let mut out = Vec::new();
        loop {
            self.ws();
            if self.peek() == Some(close) {
                self.i += 1;
                return Ok(out);
            }
            if !out.is_empty() {
                self.expect(b',')?;
                self.ws();
            }
            if self.peek() == Some(b'!') {
                self.i += 1;
                let name = self.feat_name()?;
                out.push(FeatTest {
                    name,
                    test: Test::Absent,
                });
                continue;
            }
            let name = self.feat_name()?;
            self.ws();
            let test = if self.eat("<>") {
                match self.any_regex()? {
                    Some(re) => Test::ReNe(re),
                    None => Test::Ne(self.values()?),
                }
            } else if self.at("<") || self.at(">") {
                return Err(self.err("numeric comparisons go in a constraint, such as `X.f > 3`"));
            } else if self.eat("=") {
                self.ws();
                if self.peek() == Some(b'*') {
                    self.i += 1;
                    Test::Present
                } else {
                    match self.any_regex()? {
                        Some(re) => Test::ReEq(re),
                        None => Test::Eq(self.values()?),
                    }
                }
            } else {
                Test::Present
            };
            out.push(FeatTest { name, test });
        }
    }

    fn feat_name(&mut self) -> Result<String, ParseError> {
        self.ws();
        let start = self.i;
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-' || c == b':')
        {
            self.i += 1;
        }
        if self.i == start {
            return Err(self.err("expected a feature name"));
        }
        Ok(self.src[start..self.i].to_string())
    }

    fn edge_spec(&mut self) -> Result<EdgeSpec, ParseError> {
        // after `-[`
        let start = self.i;
        let mut depth_quote = false;
        let mut end = None;
        let mut j = self.i;
        while j < self.s.len() {
            let c = self.s[j];
            if c == b'"' {
                depth_quote = !depth_quote;
            } else if c == b'\\' && depth_quote {
                j += 1;
            } else if c == b']' && !depth_quote {
                end = Some(j);
                break;
            }
            j += 1;
        }
        let end = end.ok_or_else(|| self.err("unterminated edge label"))?;
        let inner = &self.src[start..end];
        let trimmed = inner.trim();
        let spec = if trimmed.starts_with("re\"") {
            self.ws();
            self.i += 3;
            let re = self.regex()?;
            self.expect(b']')?;
            EdgeSpec::Re(re)
        } else if let Some(rest) = trimmed.strip_prefix('^') {
            self.i = end + 1;
            EdgeSpec::NotLabels(split_labels(rest))
        } else if outside_quotes(inner)
            .iter()
            .any(|c| matches!(c, b'=' | b'<' | b'!'))
        {
            EdgeSpec::Feats(self.feat_tests(b']')?)
        } else {
            self.i = end + 1;
            EdgeSpec::Labels(split_labels(trimmed))
        };
        if !self.eat("->") {
            return Err(self.err("expected `]->`"));
        }
        Ok(spec)
    }

    fn endpoint(&mut self) -> Result<Option<String>, ParseError> {
        self.ws();
        if self.peek() == Some(b'*') {
            self.i += 1;
            return Ok(None);
        }
        self.ident()
            .map(Some)
            .ok_or_else(|| self.err("expected a node name"))
    }

    fn operand_rest(&mut self, name: String) -> Result<Operand, ParseError> {
        // after `name.`
        let feat = self.feat_name()?;
        Ok(if name == "meta" {
            Operand::Meta(feat)
        } else {
            Operand::Feat(name, feat)
        })
    }

    fn rhs(&mut self) -> Result<Operand, ParseError> {
        if let Some(re) = self.any_regex()? {
            return Ok(Operand::Re(re));
        }
        if self.peek() == Some(b'"') {
            self.i += 1;
            return Ok(Operand::Str(self.string_body()?));
        }
        let save = self.i;
        if let Some(id) = self
            .ident()
            .filter(|id| !id.starts_with(|c: char| c.is_ascii_digit()))
        {
            if self.peek() == Some(b'.') {
                self.i += 1;
                return self.operand_rest(id);
            }
        }
        self.i = save;
        let v = self.bare().ok_or_else(|| self.err("expected a value"))?;
        self.check_bare(&v)?;
        Ok(match number(&v) {
            Some(n) => Operand::Num(n),
            None => Operand::Str(v),
        })
    }

    fn cmp_op(&mut self) -> Option<CmpOp> {
        for (lit, op) in [
            ("<>", CmpOp::Ne),
            ("<=", CmpOp::Le),
            (">=", CmpOp::Ge),
            ("=", CmpOp::Eq),
            ("<", CmpOp::Lt),
            (">", CmpOp::Gt),
        ] {
            if self.eat(lit) {
                return Some(op);
            }
        }
        None
    }

    fn clauses(&mut self) -> Result<Vec<Clause>, ParseError> {
        let mut out = Vec::new();
        loop {
            self.ws();
            match self.peek() {
                None => return Err(self.err("missing `}`")),
                Some(b'}') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b';') => {
                    self.i += 1;
                    continue;
                }
                _ => {}
            }
            out.push(self.clause()?);
            self.ws();
            if !matches!(self.peek(), Some(b';') | Some(b'}')) {
                return Err(self.err("expected `;` or `}` after a clause"));
            }
        }
    }

    fn clause(&mut self) -> Result<Clause, ParseError> {
        self.ws();
        if self.peek() == Some(b'!') {
            self.i += 1;
            let name = self
                .ident()
                .ok_or_else(|| self.err("expected a node name after `!`"))?;
            self.expect(b'.')?;
            let feat = self.feat_name()?;
            return Ok(if name == "meta" {
                Clause::HasMeta {
                    feat,
                    present: false,
                }
            } else {
                Clause::Has {
                    node: name,
                    feat,
                    present: false,
                }
            });
        }
        if self.peek() == Some(b'*') {
            self.i += 1;
            return self.edge_from(None, None);
        }
        let name = self.ident().ok_or_else(|| self.err("expected a clause"))?;
        self.ws();
        if name == "global" && self.peek() == Some(b'.') {
            self.i += 1;
            let g = self.ident().unwrap_or_default();
            let (kind, positive) = global_kind(&g)
                .ok_or_else(|| self.err(&format!("unknown global constraint `{g}`")))?;
            return Ok(Clause::Global { kind, positive });
        }
        if (name == "length" || name == "delta") && self.peek() == Some(b'(') {
            return self.distance(name == "delta");
        }
        // Named edge: `e: X -> Y`
        if self.peek() == Some(b':') {
            self.i += 1;
            let src = self.endpoint()?;
            return self.edge_from(Some(name), src);
        }
        if self.at("><") || (self.at("<>") && !self.at("<>>")) {
            let rel = if self.at("><") {
                EdgeRel::Cross
            } else {
                EdgeRel::Disjoint
            };
            self.i += 2;
            let b = self
                .ident()
                .ok_or_else(|| self.err("expected an edge name"))?;
            return Ok(Clause::EdgeRel { a: name, b, rel });
        }
        match self.peek() {
            Some(b'[') => {
                self.i += 1;
                let mut alts = vec![self.feat_tests(b']')?];
                loop {
                    let save = self.i;
                    if self.eat("|") && self.eat("[") {
                        alts.push(self.feat_tests(b']')?);
                    } else {
                        self.i = save;
                        break;
                    }
                }
                Ok(Clause::Node { name, alts })
            }
            Some(b'-') => self.edge_from(None, Some(name)),
            Some(b'.') => {
                self.i += 1;
                let lhs = self.operand_rest(name)?;
                let save = self.i;
                match self.cmp_op() {
                    Some(op) => {
                        let rhs = self.rhs()?;
                        let numeric = !matches!(op, CmpOp::Eq | CmpOp::Ne);
                        if numeric
                            && !matches!(
                                rhs,
                                Operand::Num(_) | Operand::Feat(..) | Operand::Meta(_)
                            )
                        {
                            return Err(self.err(
                                "`<`, `<=`, `>` and `>=` compare with a number or a feature",
                            ));
                        }
                        Ok(Clause::Cmp { lhs, op, rhs })
                    }
                    None => {
                        self.i = save;
                        Ok(match lhs {
                            Operand::Feat(node, feat) => Clause::Has {
                                node,
                                feat,
                                present: true,
                            },
                            Operand::Meta(feat) => Clause::HasMeta {
                                feat,
                                present: true,
                            },
                            _ => unreachable!(),
                        })
                    }
                }
            }
            Some(b'<') | Some(b'>') => {
                let (kind, reverse) = if self.eat("<<") {
                    (Order::Before, false)
                } else if self.eat(">>") {
                    (Order::Before, true)
                } else if self.eat("<") {
                    (Order::Immediate, false)
                } else {
                    self.i += 1;
                    (Order::Immediate, true)
                };
                let other = self
                    .ident()
                    .ok_or_else(|| self.err("expected a node name"))?;
                let (before, after) = if reverse {
                    (other, name)
                } else {
                    (name, other)
                };
                Ok(Clause::Order {
                    before,
                    after,
                    kind,
                })
            }
            Some(b'(') => Err(self.err(&format!("`{name}(...)` constraints are not supported"))),
            _ => Err(self.err(&format!("unexpected text after `{name}`"))),
        }
    }

    /// `length(X, Y) op n` or `delta(X, Y) op n`, after the function name.
    fn distance(&mut self, delta: bool) -> Result<Clause, ParseError> {
        self.expect(b'(')?;
        let a = self
            .ident()
            .ok_or_else(|| self.err("expected a node name"))?;
        self.expect(b',')?;
        let b = self
            .ident()
            .ok_or_else(|| self.err("expected a node name"))?;
        self.expect(b')')?;
        let op = self
            .cmp_op()
            .ok_or_else(|| self.err("expected a comparison"))?;
        let v = self.bare().ok_or_else(|| self.err("expected a number"))?;
        let n = v
            .parse::<i64>()
            .map_err(|_| self.err(&format!("expected a whole number, not `{v}`")))?;
        Ok(Clause::Distance { delta, a, b, op, n })
    }

    /// The clauses of a `global` item, after its `{`: `is_tree`, `is_not_projective`,
    /// `sent_id = "a"|"b"`, `text = re".."`.
    fn global_clauses(&mut self) -> Result<Vec<Clause>, ParseError> {
        let mut out = Vec::new();
        loop {
            self.ws();
            match self.peek() {
                None => return Err(self.err("missing `}`")),
                Some(b'}') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b';') => {
                    self.i += 1;
                    continue;
                }
                _ => {}
            }
            let name = self.feat_name()?;
            self.ws();
            if let Some((kind, positive)) = global_kind(&name) {
                if matches!(self.peek(), Some(b';') | Some(b'}')) {
                    out.push(Clause::Global { kind, positive });
                    continue;
                }
            }
            let test = if self.eat("<>") {
                match self.any_regex()? {
                    Some(re) => Test::ReNe(re),
                    None => Test::Ne(self.values()?),
                }
            } else if self.eat("=") {
                self.ws();
                if self.peek() == Some(b'*') {
                    self.i += 1;
                    Test::Present
                } else {
                    match self.any_regex()? {
                        Some(re) => Test::ReEq(re),
                        None => Test::Eq(self.values()?),
                    }
                }
            } else {
                return Err(self.err(&format!("unknown global constraint `{name}`")));
            };
            out.push(Clause::MetaTest { feat: name, test });
            self.ws();
            if !matches!(self.peek(), Some(b';') | Some(b'}')) {
                return Err(self.err("expected `;` or `}` after a clause"));
            }
        }
    }

    fn edge_from(
        &mut self,
        name: Option<String>,
        src: Option<String>,
    ) -> Result<Clause, ParseError> {
        self.ws();
        if self.eat("->>") {
            let tgt = self.endpoint()?;
            return match (src, tgt) {
                (Some(src), Some(tgt)) if name.is_none() => Ok(Clause::Dominance { src, tgt }),
                _ => Err(self.err("`->>` needs two named nodes and no edge name")),
            };
        }
        let spec = if self.eat("->") {
            EdgeSpec::Any
        } else if self.eat("-[") {
            self.edge_spec()?
        } else {
            return Err(self.err("expected `->` or `-[`"));
        };
        let tgt = self.endpoint()?;
        if src.is_none() && tgt.is_none() {
            return Err(self.err("an edge needs at least one named node"));
        }
        Ok(Clause::Edge {
            name,
            src,
            tgt,
            spec,
        })
    }
}

fn outside_quotes(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut q = false;
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' {
            q = !q;
        } else if q && c == b'\\' {
            i += 1;
        } else if !q {
            out.push(c);
        }
        i += 1;
    }
    out
}

fn split_labels(s: &str) -> Vec<String> {
    s.split('|')
        .map(|x| x.trim().trim_matches('"').to_string())
        .collect()
}
