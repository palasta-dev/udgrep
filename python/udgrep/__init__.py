"""udgrep: search Universal Dependencies treebanks with Grew-style requests.

The API follows grewpy's, so most code can switch by changing the import:

    import udgrep
    udgrep.set_config("ud")
    corpus = udgrep.Corpus("treebank.conllu")
    corpus.search(udgrep.Request("pattern { V [upos=VERB]; V -[nsubj]-> S }"))
    # [{'sent_id': 's1', 'matching': {'nodes': {'V': '2', 'S': '1'}, 'edges': {}}}, ...]
"""
from __future__ import annotations

import os
from pathlib import Path
from typing import Iterable, Mapping, Optional, Sequence, Union

from ._feats import UD_FEATS
from ._udgrep import NativeCorpus, __version__

__all__ = ["Corpus", "Graph", "Request", "set_config", "__version__"]

_CONFIGS = ("ud", "sud", "sequoia", "basic")
_config = "ud"


def set_config(name: str) -> None:
    """How corpora loaded from now on split edge labels into features, as in grewpy:
    "ud" (`nmod:poss` is 1=nmod, 2=poss), "sud" (adds `@deep`), "sequoia" (`S:`/`D:` prefixes)
    or "basic" (the whole label is `1`)."""
    global _config
    if name not in _CONFIGS:
        raise ValueError(f"unknown config {name!r}: use one of {', '.join(_CONFIGS)}")
    _config = name


class Request:
    """A request: `pattern`, `with`, `without` and `global` items.

    Request("pattern { X [upos=VERB] } without { X -[obj]-> Y }")
    Request().pattern("X [upos=VERB]").without("X -[obj]-> Y")
    """

    def __init__(self, *items: Union[str, "Request"]):
        self._parts: list[str] = []
        for item in items:
            self._parts.append(str(item))

    def _add(self, kind: str, clauses: Sequence[str]) -> "Request":
        new = Request(*self._parts)
        for c in clauses:
            new._parts.append(f"{kind} {{ {c} }}")
        return new

    def pattern(self, *clauses: str) -> "Request":
        return self._add("pattern", clauses)

    def without(self, *clauses: str) -> "Request":
        return self._add("without", clauses)

    def with_(self, *clauses: str) -> "Request":
        return self._add("with", clauses)

    def global_(self, *clauses: str) -> "Request":
        return self._add("global", clauses)

    def __str__(self) -> str:
        return "\n".join(self._parts)

    def __repr__(self) -> str:
        return f"Request({str(self)!r})"


RequestLike = Union[Request, str]


def _label_dict(label) -> dict:
    """A label as grewpy's FsEdge holds it. grewpy splits a string label on SUD separators
    (`:` for 2, `@` for deep, `/` for type) whatever the config, or reads `f=v,g=w`."""
    if isinstance(label, dict):
        return dict(label)
    s = label
    if "=" in s:
        return dict(item.split("=", 1) for item in s.split(","))
    out = {}
    for key, sep in (("type", "/"), ("deep", "@"), ("2", ":")):
        if sep in s:
            s, v = s.rsplit(sep, 1)
            out[key] = v
    out["1"] = s
    return out


class Graph:
    """One sentence as grewpy shows it: `features` maps node ids to their features, `sucs` maps
    a node id to its (target id, label) out-edges, plus `order` (node ids) and `meta`."""

    def __init__(self, data: Optional[dict] = None, **kwargs):
        if isinstance(data, Graph):
            self.features = dict(data.features)
            self.sucs = {k: list(v) for k, v in data.sucs.items()}
            self.meta = dict(data.meta)
            self.order = list(data.order)
        elif isinstance(data, dict):
            self.features = data["nodes"]
            self.sucs = {}
            for e in data.get("edges", []):
                self.sucs.setdefault(e["src"], []).append((e["tar"], _label_dict(e["label"])))
            self.meta = data.get("meta", {})
            self.order = data.get("order", [])
        else:
            self.features = kwargs.get("features", {})
            self.sucs = kwargs.get("sucs", {})
            self.meta = kwargs.get("meta", {})
            self.order = kwargs.get("order", [])

    @classmethod
    def from_json(cls, data: dict) -> "Graph":
        return cls(data)

    def json_data(self) -> dict:
        edges = []
        for n, out in self.sucs.items():
            for tar, label in out:
                if len(label) == 1 and "1" in label:
                    label = label["1"]
                edges.append({"src": n, "label": label, "tar": tar})
        return {"nodes": self.features, "edges": edges, "order": self.order, "meta": self.meta}

    def __len__(self) -> int:
        return len(self.features)

    def __getitem__(self, nid: str) -> dict:
        return self.features[nid]

    def __iter__(self):
        return iter(self.features)

    def triples(self) -> list:
        """The edges as (source, label, target)."""
        return [(n, e, s) for n in self.sucs for s, e in self.sucs[n]]

    def edge(self, n: str, m: str) -> Optional[dict]:
        """The label of the first edge from n to m, or None."""
        for k, v in self.sucs.get(n, []):
            if k == m:
                return v
        return None

    def edges(self, n: str, m: str) -> list:
        """The labels of every edge from n to m."""
        return [v for k, v in self.sucs.get(n, []) if k == m]

    def lower(self, n: str, m: str) -> bool:
        """Whether n comes before m."""
        return self.order.index(n) < self.order.index(m)

    def greater(self, n: str, m: str) -> bool:
        """Whether n comes after m."""
        return self.order.index(n) > self.order.index(m)

    def to_conll(self, config: Optional[str] = None) -> str:
        """The sentence as CoNLL-U, written the way Grew writes it."""
        return _to_conll(self, config or _config, list(self.meta.items()))

    def __repr__(self) -> str:
        return f"Graph({self.meta.get('sent_id', '')!r}, {len(self)} nodes)"


_COLUMNS = ("form", "lemma", "upos", "xpos", "textform", "wordform")


def _compact(label: dict) -> str:
    """The text of a label for a DEPREL or DEPS column: `1:2@deep/type`, after `S:` or `D:` for
    sequoia's `kind`."""
    out = {"surf": "S:", "deep": "D:"}.get(label.get("kind", ""), "") + label.get("1", "")
    for k, sep in (("2", ":"), ("deep", "@"), ("type", "/")):
        if k in label:
            out += sep + label[k]
    return out


def _to_conll(g: Graph, config: str, meta: list) -> str:
    lines = [v if k == "__RAW_META__" else f"# {k} = {v}" for k, v in meta]
    heads: dict = {}
    deps: dict = {}
    for src, label, tar in g.triples():
        if label.get("enhanced") == "yes":
            rest = {k: v for k, v in label.items() if k != "enhanced"}
            deps.setdefault(tar, []).append((src, _compact(rest)))
        else:
            heads.setdefault(tar, (src, _compact(label)))
    pos = {n: i for i, n in enumerate(g.order)}
    tokens = [n for n in g.order if n != "0"]
    i = 0
    while i < len(tokens):
        n = tokens[i]
        f = g.features[n]
        # A multiword token: its textform on the first word, `_` on the next ones.
        if "." not in n and f.get("textform", f.get("form")) not in (f.get("form"), "_"):
            j = i + 1
            while j < len(tokens) and g.features[tokens[j]].get("textform") == "_" and "." not in tokens[j]:
                j += 1
            if j > i + 1:
                lines.append(f"{n}-{tokens[j - 1]}\t{f['textform']}" + "\t_" * 8)
        feats, misc = [], []
        for k in sorted(f):
            v = f[k]
            if k in _COLUMNS:
                continue
            if k == "__RAW_MISC__":
                misc.append((k, v))
                continue
            name = k
            if name.startswith("__MISC__"):
                misc.append((name[8:].replace("__", "[", 1) + ("]" if "__" in name[8:] else ""), v))
                continue
            if "__" in name:
                base, layer = name.split("__", 1)
                name = f"{base}[{layer}]"
            if config in ("sequoia", "basic") or name in UD_FEATS:
                feats.append((name, v))
            else:
                misc.append((name, v))
        def col(items):
            if not items:
                return "_"
            return "|".join(v if k == "__RAW_MISC__" else f"{k}={v}" for k, v in sorted(items, key=lambda kv: kv[0].lower()))
        head, rel = heads.get(n, ("_", "_"))
        d = sorted(deps.get(n, []), key=lambda hr: (pos.get(hr[0], 0), hr[1]))
        dcol = "|".join(f"{h}:{r}" for h, r in d) or "_"
        lines.append("\t".join([n, f.get("form", "_"), f.get("lemma", "_"), f.get("upos", "_"), f.get("xpos", "_"),
                                col(feats), head, rel, dcol, col(misc)]))
        i += 1
    return "\n".join(lines) + "\n"


def _paths(source: Union[str, os.PathLike]) -> list[str]:
    p = Path(source)
    if p.is_dir():
        return [str(f) for f in sorted(p.glob("*.conllu"))]
    return [str(p)]


def _nest(rows, leaf_list: bool) -> dict:
    """Nested dicts keyed by each value of a row's key tuple, as grewpy returns clusters."""
    out: dict = {}
    for values, item in rows:
        d = out
        for v in values[:-1]:
            d = d.setdefault(v, {})
        if leaf_list:
            d.setdefault(values[-1], []).append(item)
        else:
            d[values[-1]] = d.get(values[-1], 0) + item
    return _sorted_desc(out)


def _sorted_desc(d: dict) -> dict:
    """Clusters in grewpy's order: values from greatest to least, `__undefined__` last."""
    items = sorted(d.items(), key=lambda kv: (kv[0] != "__undefined__", kv[0]), reverse=True)
    return {k: _sorted_desc(v) if isinstance(v, dict) else v for k, v in items}


def _flatten(d: dict, parent: tuple = ()) -> dict:
    out = {}
    for k, v in d.items():
        if isinstance(v, dict):
            out.update(_flatten(v, parent + (k,)))
        else:
            out[parent + (k,)] = v
    return out


def _graph_tuple(sid: str, g: "Graph"):
    order = list(g.order) or list(g.features)
    nodes = [(str(n), [(str(k), str(v)) for k, v in g.features[n].items()]) for n in order]
    edges = [(str(n), list(_label_dict(lab).items()), str(t)) for n, lab, t in g.triples()]
    return (sid, nodes, edges, [(str(k), str(v)) for k, v in g.meta.items()])


def _config_of(corpus: "Corpus") -> str:
    return corpus._config


class Corpus:
    """A corpus held in memory.

    `data` is CoNLL-U text, a path to a .conllu file, a folder of .conllu files, a list of paths,
    or graphs: a list of `Graph` (named "0", "1", ...) or a dict {sent_id: Graph}.
    """

    def __init__(self, data: Union[str, os.PathLike, Iterable[Union[str, os.PathLike]], Mapping[str, Graph]]):
        graphs = None
        if isinstance(data, Mapping):
            graphs = [_graph_tuple(str(k), g) for k, g in data.items()]
        elif isinstance(data, (list, tuple)) and data and all(isinstance(g, Graph) for g in data):
            graphs = [_graph_tuple(str(i), g) for i, g in enumerate(data)]
        if graphs is not None:
            self._native = NativeCorpus.from_graphs(graphs, _config)
        elif isinstance(data, os.PathLike):
            self._native = NativeCorpus.from_files(_paths(data), _config)
        elif isinstance(data, str):
            if "\n" not in data and os.path.exists(data):
                self._native = NativeCorpus.from_files(_paths(data), _config)
            else:
                self._native = NativeCorpus(data, _config)
        else:
            files: list[str] = []
            for d in data:
                files += _paths(d)
            self._native = NativeCorpus.from_files(files, _config)
        self._ids: Optional[list[str]] = None
        self._config = _config

    def __len__(self) -> int:
        return len(self._native)

    def get_sent_ids(self) -> list[str]:
        if self._ids is None:
            self._ids = self._native.sent_ids()
        return list(self._ids)

    def __iter__(self):
        return iter(self.get_sent_ids())

    def get(self, sent_id: str) -> Graph:
        """The graph of the sentence `sent_id`."""
        ids = self.get_sent_ids()
        if sent_id not in ids:
            raise KeyError(sent_id)
        return Graph(self._native.graph(ids.index(sent_id)))

    def __getitem__(self, data: Union[str, int, slice]):
        """A graph by sentence id or index, or a list of graphs for a slice."""
        if isinstance(data, str):
            return self.get(data)
        ids = self.get_sent_ids()
        if isinstance(data, slice):
            return [self[i] for i in range(len(ids))[data]]
        return Graph(self._native.graph(range(len(ids))[data]))

    def get_all(self) -> dict[str, Graph]:
        """{sent_id: graph} for every sentence."""
        return {sid: Graph(self._native.graph(i)) for i, sid in enumerate(self.get_sent_ids())}

    def search(self, request: RequestLike, clustering_keys: Sequence[str] = (), flat: bool = True,
               deco: bool = False, bound: Optional[int] = None, timeout: Optional[float] = None):
        """Every match, as {"sent_id": ..., "matching": {"nodes": {name: id}, "edges": {...}}}.
        Sentences come last first, as grewpy gives them.

        With clustering keys, a dict from each key value to the matches, nested one level per
        key, or keyed by tuples of values when `flat` and there are several keys. `bound` keeps
        the first `bound` matches grewpy would find, `timeout` the ones found in that many
        seconds. `deco` numbers the matches, as grewpy does."""
        keys = list(clustering_keys or [])
        if not keys and bound is None and timeout is None and not deco:
            return self._native.search(str(request))
        rows = self._native.search_keyed(str(request), keys, bound, timeout)
        if deco:
            n = len(rows)
            for i, (_, m) in enumerate(rows):
                m["deco"] = n - i
        if not keys:
            return [m for _, m in rows]
        nested = _nest(rows, leaf_list=True)
        return _flatten(nested) if flat and len(keys) > 1 else nested

    def count(self, request: RequestLike, clustering_keys: Sequence[str] = (), flat: bool = True):
        """The number of matches, or with clustering keys a dict from key values to counts,
        shaped as for `search`."""
        keys = list(clustering_keys or [])
        if not keys:
            return self._native.count(str(request))
        nested = _nest(self._native.count_keyed(str(request), keys), leaf_list=False)
        return _flatten(nested) if flat and len(keys) > 1 else nested

    def to_conll(self) -> str:
        """The corpus as CoNLL-U, written the way Grew writes it."""
        return "\n".join(_to_conll(self[i], _config_of(self), self._native.meta_lines(i))
                         for i in range(len(self))) + "\n"

    def count_feature_values(self, include: Optional[Sequence[str]] = None,
                             exclude: Sequence[str] = ("xpos", "wordform", "textform", "SpaceAfter")) -> dict:
        """{feature: {value: count}} over every token. `include` lists the only features to
        count; otherwise `exclude` lists the ones to skip."""
        return self._native.count_feature_values(None if include is None else list(include), list(exclude))

    def search_many(self, requests: Mapping[str, RequestLike], threads: int | None = None) -> dict[str, list[dict]]:
        """Runs many requests at once, in parallel. Returns {name: matches}."""
        return self._native.search_many([(k, str(v)) for k, v in requests.items()], threads)

    def check(self, request: RequestLike) -> None:
        """Raises ValueError if the request is invalid."""
        self._native.check(str(request))
