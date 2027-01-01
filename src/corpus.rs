//! CoNLL-U loading into dependency graphs.
//!
//! Each sentence becomes a graph with an extra anchor node at position 0 (its only feature is
//! `form=__0__`), the source of the `root` relation. Token features:
//! `form`, `textform`, `wordform`, `lemma`, `upos`, `xpos`, every FEATS pair, and every MISC pair
//! (a MISC key that FEATS already has, or one of Grew's FEATS names in the ud and sud configs,
//! is stored as `__MISC__key`). A MISC column that isn't all
//! `key=value` pairs is stored whole as `__RAW_MISC__`. `_` means "no value".
//! HEAD/DEPREL give basic edges. Each DEPS pair gives a separate enhanced edge, even when a basic
//! edge with the same label joins the same nodes.
//! Empty nodes (`8.1`) are nodes in their place in the order, with `wordform=__EMPTY__` and
//! `textform=_`. Only DEPS edges reach them.
//! Labels are split into features according to the [`Config`].

use std::collections::HashMap;
use std::fmt;

pub type Sym = u32;

/// Features as (name, value) pairs.
pub type Feats = Vec<(String, String)>;

#[derive(Default, Debug)]
pub struct Interner {
    map: HashMap<String, Sym>,
    strings: Vec<String>,
}

impl Interner {
    pub fn intern(&mut self, s: &str) -> Sym {
        if let Some(&id) = self.map.get(s) {
            return id;
        }
        let id = self.strings.len() as Sym;
        self.strings.push(s.to_string());
        self.map.insert(s.to_string(), id);
        id
    }
    pub fn get(&self, s: &str) -> Option<Sym> {
        self.map.get(s).copied()
    }
    pub fn resolve(&self, id: Sym) -> &str {
        &self.strings[id as usize]
    }
    pub fn len(&self) -> usize {
        self.strings.len()
    }
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

/// How edge labels split into features, as Grew's `config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Config {
    /// `aux:pass` is `1=aux, 2=pass`; `E:nsubj` is `1=nsubj, enhanced=yes`.
    #[default]
    Ud,
    /// As `ud`, plus `@` for `deep`: `compl:obl@agent` is `1=compl, 2=obl, deep=agent`.
    /// Both also read `/` as `type`: `comp:aux@tense/m` has `type=m`.
    Sud,
    /// `S:suj:obj` is `1=suj, 2=obj, kind=surf`; `D:` gives `kind=deep`.
    Sequoia,
    /// The whole label is `1`.
    Basic,
}

impl Config {
    pub fn name(self) -> &'static str {
        match self {
            Config::Ud => "ud",
            Config::Sud => "sud",
            Config::Sequoia => "sequoia",
            Config::Basic => "basic",
        }
    }

    pub fn from_name(name: &str) -> Option<Config> {
        Some(match name {
            "ud" => Config::Ud,
            "sud" => Config::Sud,
            "sequoia" => Config::Sequoia,
            "basic" => Config::Basic,
            _ => return None,
        })
    }

    /// The features of a label written `s`, sorted by name. `deps` marks a DEPS edge.
    ///
    /// After an optional prefix (`E:` in ud and sud, `S:` or `D:` in sequoia), the text is cut at
    /// the first of each separator in turn: what comes before is the current feature, what comes
    /// after is cut again for the next one. ud: `1 :2 /type`; sud: `1 :2 @deep /type`;
    /// sequoia: `1 :2`.
    pub fn parse_label(self, s: &str, deps: bool) -> Vec<(String, String)> {
        let mut f: Vec<(String, String)> = Vec::new();
        let (rest, extra): (&str, Option<(&str, &str)>) = match self {
            Config::Ud | Config::Sud => match s.strip_prefix("E:") {
                Some(r) => (r, Some(("enhanced", "yes"))),
                None => (s, None),
            },
            Config::Sequoia => {
                if let Some(r) = s.strip_prefix("S:") {
                    (r, Some(("kind", "surf")))
                } else if let Some(r) = s.strip_prefix("D:") {
                    (r, Some(("kind", "deep")))
                } else {
                    (s, None)
                }
            }
            Config::Basic => (s, None),
        };
        let seps: &[(&str, char)] = match self {
            Config::Ud => &[("2", ':'), ("type", '/')],
            Config::Sud => &[("2", ':'), ("deep", '@'), ("type", '/')],
            Config::Sequoia => &[("2", ':')],
            Config::Basic => &[],
        };
        let mut name = self.main_feature();
        let mut cur = rest;
        for &(next, sep) in seps {
            if let Some((a, b)) = cur.split_once(sep) {
                f.push((name.to_string(), a.to_string()));
                name = next;
                cur = b;
            }
        }
        f.push((name.to_string(), cur.to_string()));
        if let Some((k, v)) = extra {
            f.push((k.to_string(), v.to_string()));
        }
        if deps && !f.iter().any(|(k, _)| k == "enhanced") {
            f.push(("enhanced".to_string(), "yes".to_string()));
        }
        f.sort();
        f
    }

    /// The compact text of a label: `nmod:poss`, `E:nsubj`, `compl:obl@agent`.
    pub fn compact(self, feats: &[(String, String)]) -> String {
        let get = |k: &str| feats.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let (prefix, seps): (&[&str], &[(&str, &str)]) = match self {
            Config::Ud => (&["enhanced"], &[("2", ":"), ("type", "/")]),
            Config::Sud => (&["enhanced"], &[("2", ":"), ("deep", "@"), ("type", "/")]),
            Config::Sequoia => (&["kind"], &[("2", ":")]),
            Config::Basic => (&[], &[]),
        };
        let known = |k: &str| {
            k == self.main_feature() || prefix.contains(&k) || seps.iter().any(|(n, _)| *n == k)
        };
        let fits = feats.iter().all(|(k, _)| known(k))
            && get(self.main_feature()).is_some()
            && get("enhanced").is_none_or(|v| v == "yes")
            && get("kind").is_none_or(|v| v == "surf" || v == "deep");
        if !fits {
            return feats
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(",");
        }
        let mut out = String::new();
        if get("enhanced").is_some() {
            out.push_str("E:");
        }
        match get("kind") {
            Some("surf") => out.push_str("S:"),
            Some("deep") => out.push_str("D:"),
            _ => {}
        }
        out.push_str(get(self.main_feature()).unwrap());
        for (name, sep) in seps {
            if let Some(v) = get(name) {
                out.push_str(sep);
                out.push_str(v);
            }
        }
        out
    }

    /// The feature that alone makes a plain label, shown as a bare string.
    pub fn main_feature(self) -> &'static str {
        "1"
    }
}

/// An edge label as a feature structure, plus its compact text (`nmod:poss`, `E:nsubj`).
#[derive(Debug, Clone)]
pub struct Label {
    pub compact: String,
    /// (feature name, value), sorted by name: "1", "2", "deep", "enhanced", "kind", "type".
    pub feats: Vec<(String, String)>,
    pub enhanced: bool,
}

impl Label {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.feats
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Whether grewpy shows this label as a bare string (only `1=...`) rather than a dict.
    pub fn is_plain(&self, config: Config) -> bool {
        self.feats.len() == 1 && self.feats[0].0 == config.main_feature()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Edge {
    pub node: u32,
    pub label: u32,
}

#[derive(Debug, Default)]
pub struct Node {
    /// Sorted by feature name symbol.
    pub feats: Vec<(Sym, Sym)>,
}

impl Node {
    #[inline]
    pub fn get(&self, name: Sym) -> Option<Sym> {
        // Nodes have few features: a linear scan beats a binary search here.
        self.feats.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
    }
}

#[derive(Debug, Default)]
pub struct Sentence {
    pub sent_id: String,
    /// Comment lines in order. A key given twice counts with its last value.
    pub meta: Vec<(String, String)>,
    /// CoNLL-U ID of each node; node 0 is the anchor, "0".
    pub ids: Vec<String>,
    pub nodes: Vec<Node>,
    pub out: Vec<Vec<Edge>>,
    pub inc: Vec<Vec<Edge>>,
}

#[derive(Debug)]
pub struct LoadError {
    pub line: usize,
    pub msg: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CoNLL-U line {}: {}", self.line, self.msg)
    }
}

pub struct Corpus {
    pub config: Config,
    pub syms: Interner,
    pub labels: Vec<Label>,
    label_ids: HashMap<Vec<(String, String)>, u32>,
    pub sentences: Vec<Sentence>,
    /// (feature, value) -> sentences that have a node with it, ascending.
    pub index: HashMap<(Sym, Sym), Vec<u32>>,
    pub f_form: Sym,
}

const COLS: usize = 10;

/// The feature names Grew treats as FEATS in the ud and sud configs. A MISC feature with one of
/// these names is stored as `__MISC__name`.
pub const UD_FEATS: &[&str] = &[
    "Abbr",
    "Accomp",
    "AdjType",
    "AdpType",
    "AdvType",
    "Advlz",
    "Agglutination",
    "Also",
    "Analyt",
    "Animacy",
    "Animacy[gram]",
    "Animacy[obj]",
    "Aspect",
    "Aspect[add]",
    "Assoc",
    "BadStyle",
    "Case",
    "Case[dsauf]",
    "Case[sauf]",
    "Case[stack]",
    "Case[stackb]",
    "Caus",
    "Cfm",
    "Clas",
    "Class",
    "CleftType",
    "Clitic",
    "Clusivity",
    "Clusivity[obj]",
    "Clusivity[p]",
    "Clusivity[psor]",
    "Clusivity[subj]",
    "Compound",
    "Comt",
    "Conces",
    "ConjType",
    "Conjug",
    "ConvType",
    "Connegative",
    "Contrast",
    "Contv",
    "Corf",
    "Decl",
    "Definite",
    "Definitizer",
    "Degree",
    "Deixis",
    "DeixisRef",
    "Deixis[psor]",
    "Delib",
    "Deo",
    "Derivation",
    "Determ",
    "Detrans",
    "Dev",
    "Dialect",
    "Dist",
    "Dyn",
    "Echo",
    "Emph",
    "Emphatic",
    "Encl",
    "Epenthesis",
    "Ergative",
    "Evident",
    "Excl",
    "ExtPos",
    "Fact",
    "False",
    "Foc",
    "Focus",
    "FocusType",
    "Foreign",
    "Form",
    "Fragment",
    "Gender",
    "Gender[abs]",
    "Gender[app]",
    "Gender[cs]",
    "Gender[dat]",
    "Gender[erg]",
    "Gender[io]",
    "Gender[lo]",
    "Gender[obj]",
    "Gender[po]",
    "Gender[psor]",
    "Gender[refl]",
    "Gender[ro]",
    "Gender[spkr]",
    "Gender[subj]",
    "HebBinyan",
    "HebExistential",
    "Hnfc",
    "Hort",
    "Htp",
    "Hum",
    "Human",
    "Hyph",
    "Imprs",
    "Impersonal",
    "Incorp",
    "InfForm",
    "InflClass",
    "InflClass[nominal]",
    "Int",
    "InfStruct",
    "Intens",
    "Intense",
    "Intension",
    "Irr",
    "LangId",
    "Language",
    "Link",
    "Log",
    "LongForm",
    "Modal",
    "Modality",
    "Mood",
    "Morph",
    "Movement",
    "Mutation",
    "NameType",
    "NCount",
    "NegationType",
    "Neutral",
    "Nizba",
    "Nmzr",
    "Nominal",
    "Nomzr",
    "NonFoc",
    "NounBase",
    "NounClass",
    "NounClass[iobj]",
    "NounClass[obj]",
    "NounClass[psed]",
    "NounClass[psor]",
    "NounType",
    "Number",
    "Number[abs]",
    "Number[app]",
    "Number[dsauf]",
    "Number[sauf]",
    "Number[cs]",
    "Number[dat]",
    "Number[erg]",
    "Number[grnd]",
    "Number[io]",
    "Number[iobj]",
    "Number[lo]",
    "Number[obj]",
    "Number[p]",
    "Number[po]",
    "Number[psed]",
    "Number[psor]",
    "Number[refl]",
    "Number[ro]",
    "Number[subj]",
    "NumForm",
    "NumType",
    "NumValue",
    "Obl",
    "Orth",
    "PartForm",
    "PartType",
    "PartTypeQpm",
    "Pcl",
    "Person",
    "Person[abs]",
    "Person[app]",
    "Person[cs]",
    "Person[dat]",
    "Person[erg]",
    "Person[grnd]",
    "Person[io]",
    "Person[iobj]",
    "Person[lo]",
    "Person[obj]",
    "Person[po]",
    "Person[psed]",
    "Person[psor]",
    "Person[refl]",
    "Person[ro]",
    "Person[subj]",
    "Polarity",
    "Polite",
    "Polite[abs]",
    "Polite[dat]",
    "Polite[erg]",
    "Position",
    "Poss",
    "Possessed",
    "Pred",
    "Prefix",
    "PrepCase",
    "PrepForm",
    "Priv",
    "PronClass",
    "PronType",
    "Proper",
    "Prp",
    "PunctSide",
    "PunctType",
    "Purp",
    "RcpType",
    "Reach",
    "Recip",
    "Red",
    "Redup",
    "Referent",
    "Reflex",
    "Reflex[obj]",
    "Reflex[subj]",
    "Rel",
    "Reln",
    "RelType",
    "Report",
    "Speech",
    "StatPrep",
    "Strength",
    "Style",
    "Subcat",
    "SubForm",
    "SubGender",
    "Subord",
    "Subordinative",
    "Tense",
    "Top",
    "Trans",
    "Tv",
    "Typo",
    "Uninflect",
    "Valency",
    "Variant",
    "Ventive",
    "VerbClass",
    "VerbForm",
    "VerbStem",
    "VerbType",
    "Voice",
    "Voice[add]",
    "Shared",
];

impl Corpus {
    pub fn new() -> Corpus {
        Corpus::with_config(Config::Ud)
    }

    pub fn with_config(config: Config) -> Corpus {
        let mut syms = Interner::default();
        let f_form = syms.intern("form");
        for name in ["textform", "wordform", "lemma", "upos", "xpos", "__0__"] {
            syms.intern(name);
        }
        Corpus {
            config,
            syms,
            labels: Vec::new(),
            label_ids: HashMap::new(),
            sentences: Vec::new(),
            index: HashMap::new(),
            f_form,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Result<Corpus, LoadError> {
        let mut c = Corpus::new();
        c.add_conllu(text)?;
        Ok(c)
    }

    fn label(&mut self, rel: &str, deps: bool) -> u32 {
        let feats = self.config.parse_label(rel, deps);
        self.label_of(feats)
    }

    fn label_of(&mut self, mut feats: Vec<(String, String)>) -> u32 {
        feats.sort();
        if let Some(&id) = self.label_ids.get(&feats) {
            return id;
        }
        let id = self.labels.len() as u32;
        self.labels.push(Label {
            compact: self.config.compact(&feats),
            enhanced: feats.iter().any(|(k, _)| k == "enhanced"),
            feats: feats.clone(),
        });
        self.label_ids.insert(feats, id);
        id
    }

    pub fn add_conllu(&mut self, text: &str) -> Result<(), LoadError> {
        let mut comments: Vec<(String, String)> = Vec::new();
        let mut rows: Vec<(usize, Vec<&str>)> = Vec::new();
        let mut mwt: Vec<(u32, u32, &str)> = Vec::new();
        let mut lineno = 0;
        for line in text.split('\n') {
            lineno += 1;
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.trim().is_empty() {
                if !rows.is_empty() {
                    self.add_sentence(
                        std::mem::take(&mut comments),
                        std::mem::take(&mut rows),
                        std::mem::take(&mut mwt),
                    )?;
                }
                comments.clear();
                mwt.clear();
                continue;
            }
            if let Some(rest) = line.strip_prefix('#') {
                let rest = rest.trim();
                match rest.split_once('=') {
                    Some((k, v)) => comments.push((k.trim().to_string(), v.trim().to_string())),
                    // Grew keeps a comment that isn't `key = value` whole.
                    None => comments.push(("__RAW_META__".to_string(), line.to_string())),
                }
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() != COLS {
                return Err(LoadError {
                    line: lineno,
                    msg: format!("expected 10 columns, got {}", cols.len()),
                });
            }
            let id = cols[0];
            if let Some((a, b)) = id.split_once('-') {
                let (a, b) = (a.parse().ok(), b.parse().ok());
                if let (Some(a), Some(b)) = (a, b) {
                    mwt.push((a, b, cols[1]));
                }
                continue;
            }
            rows.push((lineno, cols));
        }
        if !rows.is_empty() {
            self.add_sentence(comments, rows, mwt)?;
        }
        Ok(())
    }

    fn add_sentence(
        &mut self,
        meta: Vec<(String, String)>,
        rows: Vec<(usize, Vec<&str>)>,
        mwt: Vec<(u32, u32, &str)>,
    ) -> Result<(), LoadError> {
        let sidx = self.sentences.len() as u32;
        let sent_id = meta
            .iter()
            .find(|(k, _)| k == "sent_id")
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| format!("_sentence_{}", sidx + 1));
        let n = rows.len() + 1;
        let mut s = Sentence {
            sent_id,
            meta,
            ids: Vec::with_capacity(n),
            nodes: Vec::with_capacity(n),
            out: vec![Vec::new(); n],
            inc: vec![Vec::new(); n],
        };
        let f = |c: &mut Corpus, name: &str| c.syms.intern(name);
        let (f_form, f_textform, f_wordform, f_lemma, f_upos, f_xpos) = (
            self.f_form,
            f(self, "textform"),
            f(self, "wordform"),
            f(self, "lemma"),
            f(self, "upos"),
            f(self, "xpos"),
        );
        let anchor = self.syms.intern("__0__");
        s.ids.push("0".into());
        s.nodes.push(Node {
            feats: vec![(f_form, anchor)],
        });
        let entry = self.index.entry((f_form, anchor)).or_default();
        entry.push(sidx);

        let mut pos_of: HashMap<&str, u32> = HashMap::with_capacity(n);
        pos_of.insert("0", 0);
        for (i, (_, cols)) in rows.iter().enumerate() {
            pos_of.insert(cols[0], (i + 1) as u32);
        }

        for (i, (line, cols)) in rows.iter().enumerate() {
            let me = (i + 1) as u32;
            let mut feats: Vec<(Sym, Sym)> = Vec::with_capacity(12);
            let form = self.syms.intern(cols[1]);
            feats.push((f_form, form));
            let empty = cols[0].contains('.');
            let tok_id: u32 = cols[0].parse().unwrap_or(0);
            let textform = match mwt.iter().find(|(a, b, _)| *a <= tok_id && tok_id <= *b) {
                _ if empty => self.syms.intern("_"),
                Some((a, _, surface)) if *a == tok_id => self.syms.intern(surface),
                Some(_) => self.syms.intern("_"),
                None => form,
            };
            feats.push((f_textform, textform));
            let wordform = if empty {
                self.syms.intern("__EMPTY__")
            } else {
                form
            };
            feats.push((f_wordform, wordform));
            for (name, col) in [(f_lemma, 2), (f_upos, 3), (f_xpos, 4)] {
                if cols[col] != "_" {
                    let v = self.syms.intern(cols[col]);
                    feats.push((name, v));
                }
            }
            let mut have: Vec<Sym> = feats.iter().map(|(k, _)| *k).collect();
            for (col, misc) in [(5, false), (9, true)] {
                if cols[col] == "_" {
                    continue;
                }
                if misc && cols[col].split('|').any(|item| !item.contains('=')) {
                    let k = self.syms.intern("__RAW_MISC__");
                    let v = self.syms.intern(cols[col]);
                    feats.push((k, v));
                    continue;
                }
                for item in cols[col].split('|') {
                    let (k, v) = item.split_once('=').unwrap_or((item, "yes"));
                    let k_raw = k;
                    let k = match k.strip_suffix(']').and_then(|x| x.split_once('[')) {
                        Some((base, layer)) => format!("{base}__{layer}"),
                        None => k.to_string(),
                    };
                    let mut ks = self.syms.intern(&k);
                    let listed = matches!(self.config, Config::Ud | Config::Sud)
                        && UD_FEATS.contains(&k_raw);
                    if misc && (listed || have.contains(&ks)) {
                        ks = self.syms.intern(&format!("__MISC__{k}"));
                    }
                    if have.contains(&ks) {
                        continue;
                    }
                    let vs = self.syms.intern(v);
                    feats.push((ks, vs));
                    have.push(ks);
                }
            }
            for &(k, v) in &feats {
                let entry = self.index.entry((k, v)).or_default();
                if entry.last() != Some(&sidx) {
                    entry.push(sidx);
                }
            }
            s.ids.push(cols[0].to_string());
            s.nodes.push(Node { feats });

            let mut add_edge =
                |c: &mut Corpus, head: &str, rel: &str, enhanced: bool| -> Result<(), LoadError> {
                    let h = *pos_of.get(head).ok_or_else(|| LoadError {
                        line: *line,
                        msg: format!("head {head} is not a token of the sentence"),
                    })?;
                    let label = c.label(rel, enhanced);
                    s.out[h as usize].push(Edge { node: me, label });
                    s.inc[me as usize].push(Edge { node: h, label });
                    Ok(())
                };
            if cols[6] != "_" && cols[7] != "_" {
                add_edge(self, cols[6], cols[7], false)?;
            }
            if cols[8] != "_" {
                if matches!(self.config, Config::Sequoia | Config::Basic) {
                    return Err(LoadError {
                        line: *line,
                        msg: format!(
                            "No secondary edges expected with config: {}",
                            self.config.name()
                        ),
                    });
                }
                for item in cols[8].split('|') {
                    if let Some((head, rel)) = item.split_once(':') {
                        add_edge(self, head, rel, true)?;
                    }
                }
            }
        }
        // Out-edges by target, in-edges by source; parallel edges by label features, as Grew
        // orders them (so `nsubj` comes before `E:nsubj`).
        let labels = &self.labels;
        let key = |e: &Edge| (e.node, &labels[e.label as usize].feats);
        for list in s.out.iter_mut().chain(s.inc.iter_mut()) {
            list.sort_by(|a, b| key(a).cmp(&key(b)));
        }
        self.sentences.push(s);
        Ok(())
    }

    /// Adds a sentence given as a graph, as grewpy's `Corpus([graph, ...])` does: `nodes` in
    /// their order with their features (node `0` included), edges as (source, label features,
    /// target).
    pub fn add_graph(
        &mut self,
        sent_id: &str,
        nodes: &[(String, Vec<(String, String)>)],
        edges: &[(String, Feats, String)],
        meta: Vec<(String, String)>,
    ) -> Result<(), LoadError> {
        let sidx = self.sentences.len() as u32;
        let n = nodes.len();
        let mut s = Sentence {
            sent_id: sent_id.to_string(),
            meta,
            ids: Vec::with_capacity(n),
            nodes: Vec::with_capacity(n),
            out: vec![Vec::new(); n],
            inc: vec![Vec::new(); n],
        };
        let mut pos_of: HashMap<&str, u32> = HashMap::with_capacity(n);
        for (i, (id, feats)) in nodes.iter().enumerate() {
            pos_of.insert(id, i as u32);
            let mut fs: Vec<(Sym, Sym)> = Vec::with_capacity(feats.len());
            for (k, v) in feats {
                let (k, v) = (self.syms.intern(k), self.syms.intern(v));
                if !fs.iter().any(|(x, _)| *x == k) {
                    fs.push((k, v));
                }
            }
            for &(k, v) in &fs {
                let entry = self.index.entry((k, v)).or_default();
                if entry.last() != Some(&sidx) {
                    entry.push(sidx);
                }
            }
            s.ids.push(id.clone());
            s.nodes.push(Node { feats: fs });
        }
        for (src, feats, tgt) in edges {
            let pos = |id: &str| {
                pos_of.get(id).copied().ok_or_else(|| LoadError {
                    line: 0,
                    msg: format!("sentence {sent_id}: edge to unknown node {id}"),
                })
            };
            let (a, b) = (pos(src)?, pos(tgt)?);
            let label = self.label_of(feats.clone());
            s.out[a as usize].push(Edge { node: b, label });
            s.inc[b as usize].push(Edge { node: a, label });
        }
        let labels = &self.labels;
        let key = |e: &Edge| (e.node, &labels[e.label as usize].feats);
        for list in s.out.iter_mut().chain(s.inc.iter_mut()) {
            list.sort_by(|a, b| key(a).cmp(&key(b)));
        }
        self.sentences.push(s);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.sentences.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sentences.is_empty()
    }
}

impl Default for Corpus {
    fn default() -> Self {
        Corpus::new()
    }
}
