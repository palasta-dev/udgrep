"""Record grewpy's clustering, bound, graph, to_conll and count_feature_values output for
tests/test_python.py.

  python bench/make_python_golden.py OUT.json
"""
import contextlib
import io
import json
import os
import sys

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):
    import grewpy

DATA = os.path.join(os.path.dirname(__file__), "..", "tests", "data")


def ordered(r):
    """Dicts as [key, value] lists, so the order survives JSON; tuple keys as lists."""
    if isinstance(r, dict):
        return [[list(k) if isinstance(k, tuple) else k, ordered(v)] for k, v in r.items()]
    if isinstance(r, list):
        return [ordered(x) for x in r]
    return r


def load(name, config):
    grewpy.set_config(config)
    with contextlib.redirect_stdout(io.StringIO()):
        return grewpy.Corpus(open(os.path.join(DATA, name), encoding="utf-8").read())


out = {"clusters": [], "bound": [], "graphs": [], "conll": [], "feature_values": []}
for conllu, cases, config in [("features.conllu", "features.clusters.json", "ud"),
                              ("labels.conllu", "labels.clusters.json", "sud"),
                              ("labels.conllu", "labels.clusters.json", "sequoia")]:
    c = load(conllu, config)
    for name, (q, keys) in json.load(open(os.path.join(DATA, cases), encoding="utf-8")).items():
        for kind in ("count", "search"):
            for flat in ((True, False) if kind == "count" else (False,)):
                try:
                    with contextlib.redirect_stdout(io.StringIO()):
                        r = ordered(getattr(c, kind)(grewpy.Request(q), clustering_keys=keys, flat=flat))
                except Exception:  # noqa: BLE001
                    r = "error"
                out["clusters"].append({"corpus": conllu, "config": config, "request": q, "keys": keys,
                                        "kind": kind, "flat": flat, "result": r})
for conllu in ("features.conllu", "small.conllu"):
    c = load(conllu, "ud")
    for q in ["pattern { X [upos=NOUN] }", "pattern { e: X -> Y }"]:
        for bound in (0, 1, 3, 10):
            out["bound"].append({"corpus": conllu, "request": q, "bound": bound,
                                 "result": c.search(grewpy.Request(q), bound=bound)})
    out["bound"].append({"corpus": conllu, "request": "pattern { X [upos=NOUN] }", "bound": 2,
                         "keys": ["X.Case"],
                         "result": ordered(c.search(grewpy.Request("pattern { X [upos=NOUN] }"),
                                                    clustering_keys=["X.Case"], bound=2))})
for conllu, config in [("features.conllu", "ud"), ("labels.conllu", "sud"), ("labels.conllu", "sequoia"),
                       ("labels.conllu", "basic")]:
    c = load(conllu, config)
    out["graphs"].append({"corpus": conllu, "config": config,
                          "graphs": {sid: c.get(sid).json_data() for sid in c.get_sent_ids()},
                          "triples": {sid: [[n, dict(e), s] for n, e, s in c.get(sid).triples()]
                                      for sid in c.get_sent_ids()}})
    out["conll"].append({"corpus": conllu, "config": config, "text": c.to_conll()})
    out["feature_values"].append({"corpus": conllu, "config": config,
                                  "default": c.count_feature_values(),
                                  "include": c.count_feature_values(include=["upos", "Case"]),
                                  "exclude": c.count_feature_values(exclude=["form"])})
json.dump(out, open(sys.argv[1], "w", encoding="utf-8"), ensure_ascii=False, indent=None)
print({k: len(v) for k, v in out.items()})
