//! The regular expressions of Grew requests: `re"..."` in the syntax of OCaml's `Str` library,
//! and `/.../` or `/.../i` in Perl syntax.
//!
//! The semantics follow the Str manual:
//! - matching works on bytes, so `.` and `[...]` see one byte of a UTF-8 character at a time;
//! - `\(` `\)` group, `\|` separates alternatives, `\b` is a word boundary, `\N` a back reference;
//! - `(`, `)`, `|`, `{`, `}` are ordinary characters;
//! - `*`, `+`, `?` are greedy; alternatives are tried left to right;
//! - a value matches when the first match found from position 0 ends at the end of the value.
//!   So `a\|ab` does not match `ab`: the first alternative wins and stops short.
//!
//! `/.../` uses Perl syntax with the same byte semantics and the same matching rule. It has
//! `(...)`, `(?:...)`, `|`, lazy and counted repetitions, `\d \w \s \b \A \z`, POSIX classes and
//! `\Q...\E`, but no lookaround, back references or inline flags, as in Grew. `/.../i` folds case
//! for ASCII and Latin-1 bytes only, so it doesn't fold Cyrillic.

use std::fmt;

#[derive(Debug, Clone)]
pub struct RegexError(pub String);

impl fmt::Display for RegexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "regex error: {}", self.0)
    }
}

#[derive(Debug, Clone)]
enum Re {
    Byte(u8),
    Any,
    Set(Box<[bool; 256]>),
    Bol,
    Eol,
    WordBoundary,
    NotWordBoundary,
    /// `\A`
    TextStart,
    /// `\z`
    TextEnd,
    /// `\Z`: the end, or before a final newline.
    TextEndNl,
    Group(usize, Box<Re>),
    Backref(usize),
    Seq(Vec<Re>),
    Alt(Vec<Re>),
    Star(Box<Re>),
    Plus(Box<Re>),
    Opt(Box<Re>),
    Repeat {
        inner: Box<Re>,
        min: usize,
        max: Option<usize>,
        greedy: bool,
    },
}

#[derive(Debug, Clone)]
pub struct StrRegex {
    re: Re,
    groups: usize,
    source: String,
    /// Perl syntax: `\w` and `\b` count `µ` (byte 0xB5) as a letter, as OCaml's Re does.
    perl: bool,
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    groups: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    fn peek2(&self) -> Option<u8> {
        self.s.get(self.i + 1).copied()
    }

    // alt := seq ( '\|' seq )*
    fn alt(&mut self, depth: usize) -> Result<Re, RegexError> {
        let mut alts = vec![self.seq(depth)?];
        while self.peek() == Some(b'\\') && self.peek2() == Some(b'|') {
            self.i += 2;
            alts.push(self.seq(depth)?);
        }
        Ok(if alts.len() == 1 {
            alts.pop().unwrap()
        } else {
            Re::Alt(alts)
        })
    }

    fn seq(&mut self, depth: usize) -> Result<Re, RegexError> {
        let mut items: Vec<Re> = Vec::new();
        loop {
            let c = match self.peek() {
                None => break,
                Some(c) => c,
            };
            if c == b'\\' {
                match self.peek2() {
                    Some(b'|') => break,
                    Some(b')') => {
                        if depth == 0 {
                            return Err(RegexError("unmatched \\)".into()));
                        }
                        break;
                    }
                    _ => {}
                }
            }
            // A postfix operator with nothing before it is an ordinary character.
            if matches!(c, b'*' | b'+' | b'?') && !items.is_empty() {
                self.i += 1;
                let last = items.pop().unwrap();
                items.push(match c {
                    b'*' => Re::Star(Box::new(last)),
                    b'+' => Re::Plus(Box::new(last)),
                    _ => Re::Opt(Box::new(last)),
                });
                continue;
            }
            items.push(self.atom(depth)?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Re::Seq(items)
        })
    }

    fn atom(&mut self, depth: usize) -> Result<Re, RegexError> {
        let c = self.peek().unwrap();
        self.i += 1;
        Ok(match c {
            b'.' => Re::Any,
            b'^' => Re::Bol,
            b'$' => Re::Eol,
            b'[' => self.set()?,
            b'\\' => {
                let d = self
                    .peek()
                    .ok_or_else(|| RegexError("trailing backslash".into()))?;
                self.i += 1;
                match d {
                    b'(' => {
                        self.groups += 1;
                        let n = self.groups;
                        let inner = self.alt(depth + 1)?;
                        if self.peek() == Some(b'\\') && self.peek2() == Some(b')') {
                            self.i += 2;
                        } else {
                            return Err(RegexError("unmatched \\(".into()));
                        }
                        Re::Group(n, Box::new(inner))
                    }
                    b'b' => Re::WordBoundary,
                    b'1'..=b'9' => Re::Backref((d - b'0') as usize),
                    // Any other quoted character stands for itself.
                    other => Re::Byte(other),
                }
            }
            other => Re::Byte(other),
        })
    }

    fn set(&mut self) -> Result<Re, RegexError> {
        let mut bits = [false; 256];
        let negate = if self.peek() == Some(b'^') {
            self.i += 1;
            true
        } else {
            false
        };
        let mut first = true;
        loop {
            let c = self
                .peek()
                .ok_or_else(|| RegexError("unterminated [".into()))?;
            if c == b']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            self.i += 1;
            if self.peek() == Some(b'-') && self.peek2().is_some_and(|n| n != b']') {
                let hi = self.peek2().unwrap();
                self.i += 2;
                for b in c..=hi {
                    bits[b as usize] = true;
                }
            } else {
                bits[c as usize] = true;
            }
        }
        if negate {
            for b in bits.iter_mut() {
                *b = !*b;
            }
        }
        Ok(Re::Set(Box::new(bits)))
    }
}

type Bits = [bool; 256];

fn range(bits: &mut Bits, lo: u8, hi: u8) {
    for b in lo..=hi {
        bits[b as usize] = true;
    }
}

/// OCaml Re's Latin-1 letter classes.
fn lower(bits: &mut Bits) {
    range(bits, b'a', b'z');
    bits[0xB5] = true;
    range(bits, 0xDF, 0xF6);
    range(bits, 0xF8, 0xFF);
}

fn upper(bits: &mut Bits) {
    range(bits, b'A', b'Z');
    range(bits, 0xC0, 0xD6);
    range(bits, 0xD8, 0xDE);
}

fn posix_class(name: &str, bits: &mut Bits) -> bool {
    match name {
        "alpha" => {
            lower(bits);
            upper(bits);
        }
        "alnum" => {
            lower(bits);
            upper(bits);
            range(bits, b'0', b'9');
        }
        "word" => {
            lower(bits);
            upper(bits);
            range(bits, b'0', b'9');
            bits[b'_' as usize] = true;
        }
        "lower" => lower(bits),
        "upper" => upper(bits),
        "digit" => range(bits, b'0', b'9'),
        "xdigit" => {
            range(bits, b'0', b'9');
            range(bits, b'a', b'f');
            range(bits, b'A', b'F');
        }
        "space" => {
            bits[b' ' as usize] = true;
            range(bits, 9, 13);
        }
        "blank" => {
            bits[b' ' as usize] = true;
            bits[b'\t' as usize] = true;
        }
        "ascii" => range(bits, 0, 127),
        "cntrl" => {
            range(bits, 0, 31);
            range(bits, 127, 159);
        }
        "print" => {
            range(bits, 32, 126);
            range(bits, 160, 255);
        }
        "graph" => {
            range(bits, 33, 126);
            range(bits, 160, 255);
        }
        "punct" => {
            range(bits, 33, 47);
            range(bits, 58, 64);
            range(bits, 91, 96);
            range(bits, 123, 126);
            range(bits, 160, 169);
            range(bits, 171, 180);
            range(bits, 182, 191);
            bits[215] = true;
            bits[247] = true;
        }
        _ => return false,
    }
    true
}

/// The other case of an ASCII or Latin-1 letter byte.
fn other_case(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' | 0xC0..=0xD6 | 0xD8..=0xDE => Some(b + 32),
        b'a'..=b'z' | 0xE0..=0xF6 | 0xF8..=0xFE => Some(b - 32),
        _ => None,
    }
}

fn negate(bits: &mut Bits) {
    for b in bits.iter_mut() {
        *b = !*b;
    }
}

struct PerlParser<'a> {
    s: &'a [u8],
    i: usize,
    groups: usize,
    icase: bool,
}

impl PerlParser<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn err<T>(&self, msg: &str) -> Result<T, RegexError> {
        Err(RegexError(format!(
            "{msg} at {} in /{}/",
            self.i,
            String::from_utf8_lossy(self.s)
        )))
    }

    fn set_of(&self, mut bits: Bits) -> Re {
        if self.icase {
            for b in 0..=255u8 {
                if bits[b as usize] {
                    if let Some(o) = other_case(b) {
                        bits[o as usize] = true;
                    }
                }
            }
        }
        Re::Set(Box::new(bits))
    }

    fn byte(&self, b: u8) -> Re {
        match other_case(b) {
            Some(o) if self.icase => {
                let mut bits = [false; 256];
                bits[b as usize] = true;
                bits[o as usize] = true;
                Re::Set(Box::new(bits))
            }
            _ => Re::Byte(b),
        }
    }

    fn alt(&mut self) -> Result<Re, RegexError> {
        let mut alts = vec![self.seq()?];
        while self.peek() == Some(b'|') {
            self.i += 1;
            alts.push(self.seq()?);
        }
        Ok(if alts.len() == 1 {
            alts.pop().unwrap()
        } else {
            Re::Alt(alts)
        })
    }

    fn seq(&mut self) -> Result<Re, RegexError> {
        let mut items: Vec<Re> = Vec::new();
        while let Some(c) = self.peek() {
            match c {
                b'|' | b')' => break,
                b'*' | b'+' | b'?' => {
                    let Some(last) = items.pop() else {
                        return self.err("nothing to repeat");
                    };
                    self.i += 1;
                    let (min, max) = match c {
                        b'*' => (0, None),
                        b'+' => (1, None),
                        _ => (0, Some(1)),
                    };
                    let r = self.quantified(last, min, max)?;
                    items.push(r);
                }
                b'{' => match self.counts() {
                    Some((min, max)) => {
                        let Some(last) = items.pop() else {
                            return self.err("nothing to repeat");
                        };
                        let r = self.quantified(last, min, max)?;
                        items.push(r);
                    }
                    None => return self.err("bad repetition"),
                },
                b'\\' if self.s.get(self.i + 1) == Some(&b'Q') => {
                    self.i += 2;
                    while self.i < self.s.len() {
                        if self.s[self.i..].starts_with(b"\\E") {
                            self.i += 2;
                            break;
                        }
                        items.push(self.byte(self.s[self.i]));
                        self.i += 1;
                    }
                }
                _ => items.push(self.atom()?),
            }
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Re::Seq(items)
        })
    }

    /// `{n}`, `{n,}` or `{n,m}` at the cursor, consumed. None (and nothing consumed) otherwise.
    fn counts(&mut self) -> Option<(usize, Option<usize>)> {
        let rest = &self.s[self.i + 1..];
        let close = rest.iter().position(|&c| c == b'}')?;
        let inner = std::str::from_utf8(&rest[..close]).ok()?;
        let num = |t: &str| -> Option<usize> {
            (!t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()))
                .then(|| t.parse().ok())
                .flatten()
        };
        let r = match inner.split_once(',') {
            None => {
                let n = num(inner)?;
                (n, Some(n))
            }
            Some((a, "")) => (num(a)?, None),
            Some((a, b)) => (num(a)?, Some(num(b)?)),
        };
        self.i += close + 2;
        Some(r)
    }

    fn quantified(&mut self, inner: Re, min: usize, max: Option<usize>) -> Result<Re, RegexError> {
        let greedy = if self.peek() == Some(b'?') {
            self.i += 1;
            false
        } else {
            true
        };
        if matches!(self.peek(), Some(b'*' | b'+' | b'?')) {
            return self.err("nested quantifier");
        }
        Ok(Re::Repeat {
            inner: Box::new(inner),
            min,
            max,
            greedy,
        })
    }

    fn atom(&mut self) -> Result<Re, RegexError> {
        let c = self.peek().unwrap();
        self.i += 1;
        Ok(match c {
            b'.' => Re::Any,
            b'^' => Re::Bol,
            b'$' => Re::Eol,
            b'[' => self.set()?,
            b'(' => {
                if self.peek() == Some(b'?') {
                    if self.s.get(self.i + 1) == Some(&b':') {
                        self.i += 2;
                    } else if self.s.get(self.i + 1) == Some(&b'#') {
                        while let Some(c) = self.peek() {
                            self.i += 1;
                            if c == b')' {
                                break;
                            }
                        }
                        return Ok(Re::Seq(Vec::new()));
                    } else {
                        return self.err("unsupported group");
                    }
                    let inner = self.alt()?;
                    if self.peek() != Some(b')') {
                        return self.err("unmatched (");
                    }
                    self.i += 1;
                    inner
                } else {
                    self.groups += 1;
                    let n = self.groups;
                    let inner = self.alt()?;
                    if self.peek() != Some(b')') {
                        return self.err("unmatched (");
                    }
                    self.i += 1;
                    Re::Group(n, Box::new(inner))
                }
            }
            b'\\' => {
                let Some(d) = self.peek() else {
                    return self.err("trailing backslash");
                };
                self.i += 1;
                match d {
                    b'b' => Re::WordBoundary,
                    b'B' => Re::NotWordBoundary,
                    b'A' => Re::TextStart,
                    b'z' => Re::TextEnd,
                    b'Z' => Re::TextEndNl,
                    b'1'..=b'9' => return self.err("back references are not supported"),
                    _ => match self.escape_class(d)? {
                        Some(bits) => self.set_of(bits),
                        None => {
                            let b = self.escape_byte(d)?;
                            self.byte(b)
                        }
                    },
                }
            }
            other => self.byte(other),
        })
    }

    /// The set for `\d`, `\w`, `\s` and their negations.
    fn escape_class(&self, d: u8) -> Result<Option<Bits>, RegexError> {
        let mut bits = [false; 256];
        let name = match d.to_ascii_lowercase() {
            b'd' => "digit",
            b'w' => "word",
            b's' => "space",
            b'p' => return self.err("unicode classes are not supported"),
            _ => return Ok(None),
        };
        posix_class(name, &mut bits);
        if d.is_ascii_uppercase() {
            negate(&mut bits);
        }
        Ok(Some(bits))
    }

    /// The byte an escape stands for, after its backslash and letter.
    fn escape_byte(&mut self, d: u8) -> Result<u8, RegexError> {
        Ok(match d {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'f' => 0x0C,
            b'e' => 0x1B,
            b'x' => {
                let hex = |c: Option<&u8>| c.and_then(|c| (*c as char).to_digit(16));
                match (hex(self.s.get(self.i)), hex(self.s.get(self.i + 1))) {
                    (Some(a), Some(b)) => {
                        self.i += 2;
                        (a * 16 + b) as u8
                    }
                    _ => return self.err("expected two hex digits after \\x"),
                }
            }
            c if c.is_ascii_alphanumeric() => return self.err("unknown escape"),
            c => c,
        })
    }

    fn set(&mut self) -> Result<Re, RegexError> {
        let mut bits = [false; 256];
        let neg = if self.peek() == Some(b'^') {
            self.i += 1;
            true
        } else {
            false
        };
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return self.err("unterminated [");
            };
            if c == b']' && !first {
                self.i += 1;
                break;
            }
            first = false;
            if c == b'[' && self.s.get(self.i + 1) == Some(&b':') {
                let rest = &self.s[self.i + 2..];
                if let Some(end) = rest.windows(2).position(|w| w == b":]") {
                    let name = String::from_utf8_lossy(&rest[..end]).to_string();
                    if !posix_class(&name, &mut bits) {
                        return self.err("unknown character class");
                    }
                    self.i += end + 4;
                    continue;
                }
            }
            self.i += 1;
            let lo = if c == b'\\' {
                let Some(d) = self.peek() else {
                    return self.err("unterminated [");
                };
                self.i += 1;
                if let Some(class) = self.escape_class(d)? {
                    for b in 0..256 {
                        bits[b] |= class[b];
                    }
                    continue;
                }
                match d {
                    b'b' => 0x08,
                    _ => self.escape_byte(d)?,
                }
            } else {
                c
            };
            if self.peek() == Some(b'-') && self.s.get(self.i + 1).is_some_and(|&n| n != b']') {
                self.i += 1;
                let mut hi = self.peek().unwrap();
                self.i += 1;
                if hi == b'\\' {
                    let Some(d) = self.peek() else {
                        return self.err("unterminated [");
                    };
                    self.i += 1;
                    hi = self.escape_byte(d)?;
                }
                if hi < lo {
                    return self.err("bad range");
                }
                range(&mut bits, lo, hi);
            } else {
                bits[lo as usize] = true;
            }
        }
        if self.icase {
            for b in 0..=255u8 {
                if bits[b as usize] {
                    if let Some(o) = other_case(b) {
                        bits[o as usize] = true;
                    }
                }
            }
        }
        if neg {
            negate(&mut bits);
        }
        Ok(Re::Set(Box::new(bits)))
    }
}

fn is_word(b: u8) -> bool {
    // Str's word characters: ASCII letters and digits, `_`, and the Latin-1 letters.
    b.is_ascii_alphanumeric() || b == b'_' || (b >= 0xC0 && b != 0xD7 && b != 0xF7)
}

fn is_perl_word(b: u8) -> bool {
    is_word(b) || b == 0xB5
}

struct Ctx<'a> {
    s: &'a [u8],
    caps: Vec<Option<(usize, usize)>>,
    perl: bool,
}

impl Ctx<'_> {
    fn word_at(&self, pos: usize) -> bool {
        pos < self.s.len()
            && if self.perl {
                is_perl_word(self.s[pos])
            } else {
                is_word(self.s[pos])
            }
    }
}

impl StrRegex {
    pub fn new(pattern: &str) -> Result<StrRegex, RegexError> {
        let mut p = Parser {
            s: pattern.as_bytes(),
            i: 0,
            groups: 0,
        };
        let re = p.alt(0)?;
        if p.i != p.s.len() {
            return Err(RegexError(format!(
                "unexpected text at {} in {:?}",
                p.i, pattern
            )));
        }
        Ok(StrRegex {
            re,
            groups: p.groups,
            source: pattern.to_string(),
            perl: false,
        })
    }

    /// A `/.../` regex. `icase` is the `i` suffix.
    pub fn perl(pattern: &str, icase: bool) -> Result<StrRegex, RegexError> {
        let mut p = PerlParser {
            s: pattern.as_bytes(),
            i: 0,
            groups: 0,
            icase,
        };
        let re = p.alt()?;
        if p.i != p.s.len() {
            return Err(RegexError(format!("unmatched ) in {pattern:?}")));
        }
        Ok(StrRegex {
            re,
            groups: p.groups,
            source: pattern.to_string(),
            perl: true,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The end of the first match starting at byte 0, if any.
    pub fn match_at_start(&self, s: &str) -> Option<usize> {
        let mut ctx = Ctx {
            s: s.as_bytes(),
            caps: vec![None; self.groups + 1],
            perl: self.perl,
        };
        let mut end = None;
        m(&self.re, &mut ctx, 0, &mut |_, p| {
            end = Some(p);
            true
        });
        end
    }

    /// Whether the whole value matches, the way Grew tests `re"..."`.
    pub fn full_match(&self, s: &str) -> bool {
        self.match_at_start(s) == Some(s.len())
    }
}

type K<'k> = dyn FnMut(&mut Ctx, usize) -> bool + 'k;

fn m(re: &Re, ctx: &mut Ctx, pos: usize, k: &mut K) -> bool {
    match re {
        Re::Byte(b) => ctx.s.get(pos) == Some(b) && k(ctx, pos + 1),
        Re::Any => matches!(ctx.s.get(pos), Some(&c) if c != b'\n') && k(ctx, pos + 1),
        Re::Set(bits) => matches!(ctx.s.get(pos), Some(&c) if bits[c as usize]) && k(ctx, pos + 1),
        Re::Bol => (pos == 0 || ctx.s[pos - 1] == b'\n') && k(ctx, pos),
        Re::Eol => (pos == ctx.s.len() || ctx.s[pos] == b'\n') && k(ctx, pos),
        Re::WordBoundary | Re::NotWordBoundary => {
            let before = pos > 0 && ctx.word_at(pos - 1);
            let after = ctx.word_at(pos);
            (before != after) == matches!(re, Re::WordBoundary) && k(ctx, pos)
        }
        Re::TextStart => pos == 0 && k(ctx, pos),
        Re::TextEnd => pos == ctx.s.len() && k(ctx, pos),
        Re::TextEndNl => {
            (pos == ctx.s.len() || (pos + 1 == ctx.s.len() && ctx.s[pos] == b'\n')) && k(ctx, pos)
        }
        Re::Group(n, inner) => {
            let n = *n;
            let saved = ctx.caps[n];
            let ok = m(inner, ctx, pos, &mut |c: &mut Ctx, p| {
                let prev = c.caps[n];
                c.caps[n] = Some((pos, p));
                if k(c, p) {
                    true
                } else {
                    c.caps[n] = prev;
                    false
                }
            });
            if !ok {
                ctx.caps[n] = saved;
            }
            ok
        }
        Re::Backref(n) => match ctx.caps.get(*n).copied().flatten() {
            Some((a, b)) => {
                let len = b - a;
                if pos + len <= ctx.s.len() && ctx.s[a..b] == ctx.s[pos..pos + len] {
                    k(ctx, pos + len)
                } else {
                    false
                }
            }
            None => false,
        },
        Re::Seq(items) => seq(items, ctx, pos, k),
        Re::Alt(alts) => alts.iter().any(|a| m(a, ctx, pos, k)),
        Re::Star(inner) => star(inner, ctx, pos, k),
        Re::Plus(inner) => m(inner, ctx, pos, &mut |c: &mut Ctx, p| star(inner, c, p, k)),
        Re::Opt(inner) => m(inner, ctx, pos, k) || k(ctx, pos),
        Re::Repeat {
            inner,
            min,
            max,
            greedy,
        } => repeat(inner, *min, *max, *greedy, 0, ctx, pos, k),
    }
}

/// `inner` `count` times so far; at least `min`, at most `max` in all.
#[allow(clippy::too_many_arguments)]
fn repeat(
    inner: &Re,
    min: usize,
    max: Option<usize>,
    greedy: bool,
    count: usize,
    ctx: &mut Ctx,
    pos: usize,
    k: &mut K,
) -> bool {
    let can_stop = count >= min;
    if !greedy && can_stop && k(ctx, pos) {
        return true;
    }
    if max.is_none_or(|m| count < m)
        && m(inner, ctx, pos, &mut |c: &mut Ctx, p| {
            // An empty repetition past the minimum would loop forever.
            (p != pos || count < min) && repeat(inner, min, max, greedy, count + 1, c, p, k)
        })
    {
        return true;
    }
    greedy && can_stop && k(ctx, pos)
}

fn seq(items: &[Re], ctx: &mut Ctx, pos: usize, k: &mut K) -> bool {
    match items.split_first() {
        None => k(ctx, pos),
        Some((first, rest)) => m(first, ctx, pos, &mut |c: &mut Ctx, p| seq(rest, c, p, k)),
    }
}

fn star(inner: &Re, ctx: &mut Ctx, pos: usize, k: &mut K) -> bool {
    // Greedy: one more repetition first, then stop. An empty repetition ends the loop.
    m(inner, ctx, pos, &mut |c: &mut Ctx, p| {
        p != pos && star(inner, c, p, k)
    }) || k(ctx, pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full(p: &str, s: &str) -> bool {
        StrRegex::new(p).unwrap().full_match(s)
    }

    #[test]
    fn anchoring_and_alternatives() {
        assert!(full("мама", "мама"));
        assert!(!full("ма", "мама"));
        assert!(!full(r"a\|ab", "ab"));
        assert!(full(r"ab\|a", "ab"));
        assert!(full(r".*\(а\|я\)ти", "читати"));
        assert!(!full(".*(а|я)", "мама"));
        assert!(full(r"кінь\|гість", "гість"));
    }

    #[test]
    fn bytes_not_characters() {
        assert!(!full("м.ма", "мама"));
        assert!(full("м..ма", "мама"));
        assert!(!full("[мн]ама", "мама"));
        assert!(full(".*[иі]й", "синій"));
    }

    #[test]
    fn sets_and_postfix() {
        assert!(full("[a-c]+x?", "abcab"));
        assert!(full("[^a]*", "bcd"));
        assert!(!full("[^a]*", "bad"));
        assert!(full("[]a]*", "]a]"));
        assert!(full("*a", "*a"));
        assert!(full(r"\(ab\)\1", "abab"));
        assert!(full("^.*$", "x"));
    }

    fn perl(p: &str, s: &str) -> bool {
        StrRegex::perl(p, false).unwrap().full_match(s)
    }

    #[test]
    fn perl_syntax() {
        assert!(perl("a|ab", "a"));
        assert!(!perl("a|ab", "ab"));
        assert!(perl("(x|ab)c?", "ab"));
        assert!(perl("a*?b", "ab"));
        assert!(perl("(?:b|d)og", "dog"));
        assert!(perl("a{1,2}b", "aab"));
        assert!(!perl("a{1,2}b", "aaab"));
        assert!(perl(".{5,}", "hello"));
        assert!(perl(r"\Qa.b\E", "a.b"));
        assert!(!perl(r"\Qa.b\E", "axb"));
        assert!(perl(r"\x61b", "ab"));
        assert!(perl(r"\d+-\w+", "12-ab_c"));
        assert!(perl("[[:alpha:]]+", "abc"));
        assert!(perl(r"\bdog\b", "dog"));
        assert!(perl(r"d\Bog", "dog"));
        assert!(perl(r"\Adog\z", "dog"));
        assert!(perl(r"do(?#note)g", "dog"));
    }

    #[test]
    fn perl_bytes_and_case() {
        assert!(!perl("м.ма", "мама"));
        assert!(perl(".{4}", "аа"));
        let icase = |p: &str, s: &str| StrRegex::perl(p, true).unwrap().full_match(s);
        assert!(icase("AB", "ab"));
        assert!(icase("[A-C]+", "abc"));
        assert!(!icase("МАМА", "мама"));
    }

    #[test]
    fn perl_rejects_what_grew_rejects() {
        for p in [
            "(?=a)a", r"(a)\1", "(?i)a", r"\p{L}", "(a", "a{", "*a", "a**",
        ] {
            assert!(StrRegex::perl(p, false).is_err(), "{p}");
        }
    }
}
