# udgrep

Search Universal Dependencies treebanks (CoNLL-U) with [Grew](https://grew.fr)-style requests, from Rust or Python.

udgrep is a fast, Rust implementation (with Python wrapper) written from Grew's public documentation and from observing what Grew returns. It's licensed MIT and has no OCaml dependency.

## Install

```bash
pip install udgrep
```

Wheels cover Linux, macOS and Windows on Python 3.9 and later.

## Speed

The course requests and sentences in `tests/data` (node, edge, regex and `without` requests), grewpy 0.7.2 with Grew 1.22 against udgrep 0.1, on an Apple Silicon laptop. Both return identical output. The second corpus is the first repeated 20 times.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/speed-dark.svg">
  <img alt="Seconds on 68,100 sentences: load 6.2 s for grewpy, 0.39 s for udgrep; search 55.6 s and 3.4 s; count 50.8 s and 1.5 s" src="docs/speed-light.svg">
</picture>

| corpus | step | grewpy | udgrep | speed-up |
|---|---|--:|--:|--:|
| 3,405 sentences, 22k tokens | load | 0.30 s | 0.02 s | 14x |
| | search every request | 3.02 s | 0.13 s | 24x |
| | count every request | 2.83 s | 0.03 s | 83x |
| 68,100 sentences, 433k tokens | load | 6.2 s | 0.39 s | 16x |
| | search every request | 55.6 s | 3.4 s | 16x |
| | count every request | 50.8 s | 1.5 s | 34x |

Most of udgrep's search time goes on building the Python result dicts. `count` shows the matching speed alone.

## Python

```python
import udgrep

udgrep.set_config("ud")                      # or "sud", "sequoia", "basic"; applies to corpora loaded after
corpus = udgrep.Corpus("treebank.conllu")    # a file, a folder, a list of paths, CoNLL-U text, or graphs
req = udgrep.Request("pattern { V [upos=VERB]; V -[obj]-> O } without { O [Case=Acc] }")

corpus.search(req)   # [{'sent_id': 's1', 'matching': {'nodes': {'V': '2', 'O': '3'}, 'edges': {}}}, ...]
corpus.count(req)
corpus.count(req, clustering_keys=["V.lemma", "O.Case"])   # {('lire', 'Acc'): 3, ...}
corpus.search(req, bound=10)                 # also clustering_keys, flat, deco, timeout
corpus.search_many({"name": req, ...}, threads=8)   # many requests in parallel: {name: matches}

corpus.get("s1")            # a Graph: features, sucs, meta, order, json_data(), triples(), to_conll()
corpus[0], corpus[2:5], corpus.get_all(), list(corpus)
corpus.to_conll()
corpus.count_feature_values()
udgrep.Corpus([graph, ...])  # or {sent_id: graph}
```

The API follows grewpy's, and every call returns what grewpy returns, in the same order, dict order included. Switching is usually a change of import. `Request(...).pattern(...).without(...).with_(...).global_(...)` builds requests piece by piece. Requests can also be plain strings.

## Command line

`pip install udgrep` also installs the `udgrep` command. `udgrep grep` and `udgrep count` take the options of `grew grep` and `grew count` and print the same text:

```bash
udgrep grep -request 'pattern { X [upos=VERB] }' -i treebank.conllu -key X.lemma
```

```bash
udgrep count -request request.req -request 'pattern { X [] }' -i corpus_folder -config sud
```

The short form prints one-line JSON or a count:

```bash
udgrep --count @request.req treebank.conllu
```

## Rust

The crate isn't on crates.io yet. Depend on a checkout in `Cargo.toml`:

```toml
udgrep = { path = "../udgrep" }
```

```rust
let corpus = udgrep::Corpus::from_str(&std::fs::read_to_string("treebank.conllu")?)?;
let req = udgrep::Request::parse(&corpus, "pattern { X [upos=VERB] }")?;
for m in req.search(&corpus)? { /* m.sent, m.nodes */ }
```

## What's supported

- Items: `pattern`, `with`, `without`, `global`. Several `pattern` items join into one pattern.
- Nodes: `X [f=v]`, `f=v1|v2`, `f<>v`, `f=re"..."`, `f=/.../`, `f=/.../i`, `f`, `f=*`, `!f`, and `X [..]|[..]`.
  `f<>v` needs `f` to be present. Clauses given twice for a node are merged, and contradictions are errors, as in Grew.
- Edges: `X -> Y`, `X -[nsubj]-> Y`, `-[a|b]->`, `-[^a|b]->`, `-[1=amod|det]->`, `-[1<>nmod, !enhanced]->`, `-[2=*]->`, `-[re"..."]->`, named edges `e: X -> Y`, and `* -[..]-> X`.
- Constraints: `X < Y`, `X << Y`, `X > Y`, `X >> Y`, `X ->> Y`, `X.f = Y.f`, `X.f <> Y.f`, `X.f = "v"`, `X.f = re"..."`, `X.f = /.../`, `X.f > 3`, `X.f`, `!X.f`, `meta.f = ...`, `length(X, Y) > 2`, `delta(X, Y) = -1`, `X.__id__ < Y.__id__`, `X.__out__ > 2`, `e.label = f.label`, `e.1 = nsubj`, `e.length`, `e.delta`, `e1 >< e2`, `e1 << e2`, `e1 <> e2`, `X << e`.
- Globals: `is_tree`, `is_forest`, `is_cyclic`, `is_projective` and their `is_not_` forms, in `global { .. }` or as `global.is_tree`, plus `global { sent_id = "a"|"b" }`.
- Clustering keys: `X.f`, `X.f/g`, `X.f[gap=10, min=0, max=100]`, `X.f[sep="-", index=1]`, `e.label`, `e.1`, `e.length`, `meta.f`, `X#Y#Z`, `X -> Y`, `X <-> Y`, `length(X, Y)`, `delta(X, Y)`, `{ X -[nsubj]-> * }` and tuples `(X.upos, e.label)`.
- Configs `ud`, `sud`, `sequoia` and `basic`, with `@deep`, `/type`, `S:` and `D:` labels.
- Nodes are matched injectively, `with` and `without` nodes included. A name ending in `$` is exempt.
- Comments start with `%`.

Not supported: graph rewriting (commands, rules, strategies, GRS files and lexicons, which only rules can use). [TODO.md](TODO.md) lists what's left. [docs/conllu.md](docs/conllu.md) describes how CoNLL-U is read, which follows Grew in every detail.

## Building from source

The Python package needs a Rust toolchain and maturin:

```bash
pip install maturin
maturin develop --release
```

## Checking against Grew

`bench/compare.py` runs every request in a JSON file through grewpy and udgrep and compares the outputs, including order. `bench/make_golden.py` records grewpy's output for `tests/data`, which `cargo test` checks against.

`tests/data/course.conllu` and `tests/data/course.requests.json` hold 3,405 Ukrainian sentences and 553 requests from a language course:

```bash
python bench/compare.py tests/data/course.requests.json tests/data/course.conllu
python bench/benchmark.py tests/data/course.requests.json tests/data/course.conllu --copies 20
```

`bench/compare_clusters.py` and `bench/compare_graphs.py` check clustering and the corpus methods the same way, and `bench/make_cli_golden.py` and `bench/make_python_golden.py` record what the tests check. `tests/data/features.*` and `tests/data/labels.*` cover the request features and the four configs.
