//! Python bindings: the `udgrep._udgrep` extension module.

use crate::cluster::Clustered;
use crate::corpus::{Config, Corpus};
use crate::matcher::{Match, Request};
use pyo3::exceptions::{PyIOError, PyValueError};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyList, PyString, PyTuple};

#[pyclass(name = "NativeCorpus", module = "udgrep._udgrep", frozen)]
struct NativeCorpus {
    corpus: Corpus,
}

fn parse_config(name: &str) -> PyResult<Config> {
    Config::from_name(name).ok_or_else(|| {
        PyValueError::new_err(format!(
            "unknown config {name:?}: use ud, sud, sequoia or basic"
        ))
    })
}

fn compile(corpus: &Corpus, text: &str) -> PyResult<Request> {
    Request::parse(corpus, text).map_err(|e| PyValueError::new_err(e.0))
}

fn label_obj<'py>(py: Python<'py>, corpus: &Corpus, label: u32) -> PyResult<Bound<'py, PyAny>> {
    let l = &corpus.labels[label as usize];
    if l.is_plain(corpus.config) {
        return Ok(PyString::new(py, &l.feats[0].1).into_any());
    }
    let d = PyDict::new(py);
    for (k, v) in &l.feats {
        d.set_item(k, v)?;
    }
    Ok(d.into_any())
}

fn matches_obj<'py>(
    py: Python<'py>,
    corpus: &Corpus,
    req: &Request,
    ms: &[Match],
) -> PyResult<Bound<'py, PyList>> {
    let names = req.node_names();
    let order = req.output_order();
    // Node names and sentence ids repeat a lot: build each Python string once.
    let py_names: Vec<Bound<'py, PyString>> = names.iter().map(|n| PyString::new(py, n)).collect();
    // Most node ids are their position ("1", "2", ...): share one Python string per position.
    let mut pos_ids: Vec<Option<Bound<'py, PyString>>> = Vec::new();
    let mut id_obj = |s: &crate::corpus::Sentence, pos: u32| -> Bound<'py, PyString> {
        let id = &s.ids[pos as usize];
        if id.parse::<u32>().ok() != Some(pos) {
            return PyString::new(py, id);
        }
        let p = pos as usize;
        if pos_ids.len() <= p {
            pos_ids.resize(p + 1, None);
        }
        pos_ids[p]
            .get_or_insert_with(|| PyString::new(py, id))
            .clone()
    };
    let (k_sent, k_matching, k_nodes, k_edges) = (
        intern!(py, "sent_id"),
        intern!(py, "matching"),
        intern!(py, "nodes"),
        intern!(py, "edges"),
    );
    let mut items: Vec<Bound<'py, PyDict>> = Vec::with_capacity(ms.len());
    let mut last_sent = u32::MAX;
    let mut sent_obj: Option<Bound<'py, PyString>> = None;
    for m in ms {
        let s = &corpus.sentences[m.sent as usize];
        if m.sent != last_sent {
            sent_obj = Some(PyString::new(py, &s.sent_id));
            last_sent = m.sent;
        }
        let nodes = PyDict::new(py);
        for &n in order {
            nodes.set_item(&py_names[n], id_obj(s, m.nodes[n]))?;
        }
        let edges = PyDict::new(py);
        for &(e, src, label, tgt) in &m.edges {
            let d = PyDict::new(py);
            d.set_item(intern!(py, "source"), id_obj(s, src))?;
            d.set_item(intern!(py, "label"), label_obj(py, corpus, label)?)?;
            d.set_item(intern!(py, "target"), id_obj(s, tgt))?;
            edges.set_item(req.edge_name(e), d)?;
        }
        let matching = PyDict::new(py);
        matching.set_item(k_nodes, nodes)?;
        matching.set_item(k_edges, edges)?;
        let item = PyDict::new(py);
        item.set_item(k_sent, sent_obj.as_ref().unwrap())?;
        item.set_item(k_matching, matching)?;
        items.push(item);
    }
    PyList::new(py, items)
}

#[pymethods]
impl NativeCorpus {
    #[new]
    #[pyo3(signature = (conllu, config="ud"))]
    fn new(py: Python<'_>, conllu: &str, config: &str) -> PyResult<Self> {
        let config = parse_config(config)?;
        let text = conllu.to_string();
        let corpus = py
            .detach(move || {
                let mut c = Corpus::with_config(config);
                c.add_conllu(&text).map(|_| c)
            })
            .map_err(|e| PyValueError::new_err(e.to_string()))?;
        Ok(NativeCorpus { corpus })
    }

    #[staticmethod]
    #[pyo3(signature = (paths, config="ud"))]
    fn from_files(py: Python<'_>, paths: Vec<String>, config: &str) -> PyResult<Self> {
        let config = parse_config(config)?;
        let corpus = py.detach(move || -> Result<Corpus, String> {
            let mut c = Corpus::with_config(config);
            for p in &paths {
                let text = std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?;
                c.add_conllu(&text).map_err(|e| format!("{p}: {e}"))?;
            }
            Ok(c)
        });
        corpus
            .map(|corpus| NativeCorpus { corpus })
            .map_err(PyIOError::new_err)
    }

    /// A corpus from graphs: (sent_id, [(node id, features)] in order, [(source, label
    /// features, target)], meta).
    #[staticmethod]
    #[pyo3(signature = (graphs, config="ud"))]
    #[allow(clippy::type_complexity)]
    fn from_graphs(
        graphs: Vec<(
            String,
            Vec<(String, Vec<(String, String)>)>,
            Vec<(String, Vec<(String, String)>, String)>,
            Vec<(String, String)>,
        )>,
        config: &str,
    ) -> PyResult<Self> {
        let mut corpus = Corpus::with_config(parse_config(config)?);
        for (sid, nodes, edges, meta) in graphs {
            corpus
                .add_graph(&sid, &nodes, &edges, meta)
                .map_err(|e| PyValueError::new_err(e.msg))?;
        }
        Ok(NativeCorpus { corpus })
    }

    fn __len__(&self) -> usize {
        self.corpus.len()
    }

    fn sent_ids(&self) -> Vec<String> {
        self.corpus
            .sentences
            .iter()
            .map(|s| s.sent_id.clone())
            .collect()
    }

    /// Checks a request without running it. Raises ValueError when it is invalid.
    fn check(&self, request: &str) -> PyResult<()> {
        compile(&self.corpus, request).map(|_| ())
    }

    fn search<'py>(&self, py: Python<'py>, request: &str) -> PyResult<Bound<'py, PyList>> {
        let corpus = &self.corpus;
        let text = request.to_string();
        let (req, ms) = py
            .detach(|| -> Result<_, String> {
                let req = Request::parse(corpus, &text).map_err(|e| e.0)?;
                let ms = req.search(corpus).map_err(|e| e.0)?;
                Ok((req, ms))
            })
            .map_err(PyValueError::new_err)?;
        matches_obj(py, corpus, &req, &ms)
    }

    /// Matches with their clustering key values: a list of (values tuple, match), in Grew's
    /// order. `bound` keeps the first `bound` matches Grew finds.
    #[pyo3(signature = (request, keys, bound=None, timeout=None))]
    fn search_keyed<'py>(
        &self,
        py: Python<'py>,
        request: &str,
        keys: Vec<String>,
        bound: Option<usize>,
        timeout: Option<f64>,
    ) -> PyResult<Bound<'py, PyList>> {
        let corpus = &self.corpus;
        let text = request.to_string();
        let (c, rows) = py
            .detach(|| -> Result<_, String> {
                let c = Clustered::parse(corpus, &text, &keys).map_err(|e| e.0)?;
                let rows = c.search(corpus, bound, timeout).map_err(|e| e.0)?;
                Ok((c, rows))
            })
            .map_err(PyValueError::new_err)?;
        let (values, ms): (Vec<Vec<String>>, Vec<Match>) = rows.into_iter().unzip();
        let objs = matches_obj(py, corpus, &c.request, &ms)?;
        let out = PyList::empty(py);
        for (v, m) in values.iter().zip(objs.iter()) {
            out.append(PyTuple::new(py, [PyTuple::new(py, v)?.into_any(), m])?)?;
        }
        Ok(out)
    }

    /// Match counts per combination of clustering key values: a list of (values tuple, count).
    fn count_keyed<'py>(
        &self,
        py: Python<'py>,
        request: &str,
        keys: Vec<String>,
    ) -> PyResult<Bound<'py, PyList>> {
        let corpus = &self.corpus;
        let text = request.to_string();
        let groups = py
            .detach(|| -> Result<_, String> {
                let c = Clustered::parse(corpus, &text, &keys).map_err(|e| e.0)?;
                c.count(corpus).map_err(|e| e.0)
            })
            .map_err(PyValueError::new_err)?;
        let out = PyList::empty(py);
        for (v, n) in groups {
            out.append((PyTuple::new(py, v)?, n))?;
        }
        Ok(out)
    }

    /// Sentence `index` as grewpy's graph JSON: {"nodes", "edges", "order", "meta"}.
    fn graph<'py>(&self, py: Python<'py>, index: usize) -> PyResult<Bound<'py, PyDict>> {
        let corpus = &self.corpus;
        let s = corpus
            .sentences
            .get(index)
            .ok_or_else(|| pyo3::exceptions::PyIndexError::new_err(index))?;
        let nodes = PyDict::new(py);
        for (id, node) in s.ids.iter().zip(&s.nodes) {
            let mut feats: Vec<(&str, &str)> = node
                .feats
                .iter()
                .map(|&(k, v)| (corpus.syms.resolve(k), corpus.syms.resolve(v)))
                .collect();
            feats.sort();
            let d = PyDict::new(py);
            for (k, v) in feats {
                d.set_item(k, v)?;
            }
            nodes.set_item(id, d)?;
        }
        // Grew lists edges last first.
        let edges = PyList::empty(py);
        for (src, out) in s.out.iter().enumerate().rev() {
            for e in out.iter().rev() {
                let d = PyDict::new(py);
                d.set_item("src", &s.ids[src])?;
                d.set_item("label", label_obj(py, corpus, e.label)?)?;
                d.set_item("tar", &s.ids[e.node as usize])?;
                edges.append(d)?;
            }
        }
        let meta = PyDict::new(py);
        for (k, v) in &s.meta {
            meta.set_item(k, v)?;
        }
        let g = PyDict::new(py);
        g.set_item("nodes", nodes)?;
        g.set_item("edges", edges)?;
        g.set_item("order", PyList::new(py, &s.ids)?)?;
        g.set_item("meta", meta)?;
        Ok(g)
    }

    /// {feature: {value: count}} over every token, as grewpy's `count_feature_values`.
    #[pyo3(signature = (include=None, exclude=Vec::new()))]
    fn count_feature_values<'py>(
        &self,
        py: Python<'py>,
        include: Option<Vec<String>>,
        exclude: Vec<String>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let corpus = &self.corpus;
        let mut counts: std::collections::BTreeMap<&str, std::collections::BTreeMap<&str, usize>> =
            Default::default();
        for s in &corpus.sentences {
            for node in s.nodes.iter().skip(1) {
                for &(k, v) in &node.feats {
                    let name = corpus.syms.resolve(k);
                    let wanted = match &include {
                        Some(inc) => inc.iter().any(|x| x == name),
                        None => !exclude.iter().any(|x| x == name),
                    };
                    if wanted {
                        *counts
                            .entry(name)
                            .or_default()
                            .entry(corpus.syms.resolve(v))
                            .or_default() += 1;
                    }
                }
            }
        }
        let out = PyDict::new(py);
        for (k, vs) in counts {
            let d = PyDict::new(py);
            for (v, n) in vs {
                d.set_item(v, n)?;
            }
            out.set_item(k, d)?;
        }
        Ok(out)
    }

    /// The comment lines of sentence `index`, in order, as (key, value) pairs.
    fn meta_lines(&self, index: usize) -> PyResult<Vec<(String, String)>> {
        self.corpus
            .sentences
            .get(index)
            .map(|s| s.meta.clone())
            .ok_or_else(|| pyo3::exceptions::PyIndexError::new_err(index))
    }

    fn count(&self, py: Python<'_>, request: &str) -> PyResult<usize> {
        let corpus = &self.corpus;
        let text = request.to_string();
        py.detach(|| {
            Request::parse(corpus, &text)
                .and_then(|r| r.count(corpus))
                .map_err(|e| e.0)
        })
        .map_err(PyValueError::new_err)
    }

    /// Runs many requests, spread over `threads` threads (default: all cores).
    /// Returns {name: matches}. Raises ValueError naming the first request that is invalid.
    #[pyo3(signature = (requests, threads=None))]
    fn search_many<'py>(
        &self,
        py: Python<'py>,
        requests: Vec<(String, String)>,
        threads: Option<usize>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let corpus = &self.corpus;
        let mut reqs = Vec::with_capacity(requests.len());
        for (name, text) in &requests {
            match Request::parse(corpus, text) {
                Ok(r) => reqs.push(r),
                Err(e) => return Err(PyValueError::new_err(format!("{name}: {}", e.0))),
            }
        }
        let n = threads
            .unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1)
            })
            .clamp(1, reqs.len().max(1));
        let results: Vec<Result<Vec<Match>, String>> = py.detach(|| {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let slots: Vec<std::sync::Mutex<Result<Vec<Match>, String>>> = (0..reqs.len())
                .map(|_| std::sync::Mutex::new(Ok(Vec::new())))
                .collect();
            std::thread::scope(|scope| {
                for _ in 0..n {
                    scope.spawn(|| loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if i >= reqs.len() {
                            break;
                        }
                        *slots[i].lock().unwrap() = reqs[i].search(corpus).map_err(|e| e.0);
                    });
                }
            });
            slots.into_iter().map(|m| m.into_inner().unwrap()).collect()
        });
        let out = PyDict::new(py);
        for (((name, _), req), ms) in requests.iter().zip(&reqs).zip(&results) {
            let ms = ms
                .as_ref()
                .map_err(|e| PyValueError::new_err(format!("{name}: {e}")))?;
            out.set_item(name, matches_obj(py, corpus, req, ms)?)?;
        }
        Ok(out)
    }
}

/// Runs the `udgrep` command with `args` and returns its exit code.
#[pyfunction]
fn run_cli(args: Vec<String>) -> u8 {
    crate::cli::run(args)
}

#[pymodule]
fn _udgrep(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<NativeCorpus>()?;
    m.add_function(wrap_pyfunction!(run_cli, m)?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    Ok(())
}
