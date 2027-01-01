"""Tests for the Python wrapper. Run: python -m pytest tests"""
import json
from pathlib import Path

import pytest

import udgrep

DATA = Path(__file__).parent / "data"
SMALL = DATA / "small.conllu"


@pytest.fixture(scope="module")
def corpus():
    return udgrep.Corpus(str(SMALL))


def test_sources_agree(tmp_path):
    text = SMALL.read_text(encoding="utf-8")
    (tmp_path / "a.conllu").write_text(text, encoding="utf-8")
    q = "pattern { X [upos=NOUN] }"
    expected = udgrep.Corpus(text).search(q)
    assert udgrep.Corpus(SMALL).search(q) == expected
    assert udgrep.Corpus(tmp_path).search(q) == expected
    assert udgrep.Corpus([SMALL]).search(q) == expected


def test_search_shape(corpus):
    assert corpus.search(udgrep.Request("pattern { e: X -[nsubj]-> Y; Y [lemma=\"мама\"] }")) == [
        {"sent_id": "s3", "matching": {"nodes": {"Y": "1", "X": "2"},
                                       "edges": {"e": {"source": "2", "label": "nsubj", "target": "1"}}}},
        {"sent_id": "s1", "matching": {"nodes": {"Y": "1", "X": "2"},
                                       "edges": {"e": {"source": "2", "label": "nsubj", "target": "1"}}}},
    ]


def test_request_builder(corpus):
    built = udgrep.Request().pattern("X [upos=VERB]").without("X -[obj]-> Y")
    assert corpus.search(built) == corpus.search("pattern { X [upos=VERB] } without { X -[obj]-> Y }")
    assert corpus.count(built) == len(corpus.search(built)) == 1


def test_search_many(corpus):
    reqs = {"verbs": "pattern { X [upos=VERB] }", "edges": "pattern { X -> Y }"}
    many = corpus.search_many(reqs, threads=2)
    assert many == {k: corpus.search(v) for k, v in reqs.items()}


def test_errors(corpus):
    with pytest.raises(ValueError):
        corpus.search("pattern { X [upos=VERB }")
    with pytest.raises(ValueError, match="bad"):
        corpus.search_many({"ok": "pattern { X [] }", "bad": "pattern { X < Y }"})
    with pytest.raises(ValueError):
        udgrep.set_config("nope")


def test_len_and_ids(corpus):
    assert len(corpus) == 3
    assert corpus.get_sent_ids() == ["s1", "s2", "s3"]


# Output recorded from grewpy with bench/make_python_golden.py.
GOLDEN = json.loads((DATA / "python.golden.json").read_text(encoding="utf-8"))


def ordered(r):
    if isinstance(r, dict):
        return [[list(k) if isinstance(k, tuple) else k, ordered(v)] for k, v in r.items()]
    if isinstance(r, list):
        return [ordered(x) for x in r]
    return r


def load(name, config="ud"):
    udgrep.set_config(config)
    try:
        return udgrep.Corpus(DATA / name)
    finally:
        udgrep.set_config("ud")


@pytest.mark.parametrize("case", GOLDEN["clusters"], ids=lambda c: f"{c['config']}-{c['kind']}-{c['keys']}")
def test_clusters_as_grewpy(case):
    c = load(case["corpus"], case["config"])
    f = getattr(c, case["kind"])
    if case["result"] == "error":
        with pytest.raises(ValueError):
            f(case["request"], clustering_keys=case["keys"], flat=case["flat"])
    else:
        assert ordered(f(case["request"], clustering_keys=case["keys"], flat=case["flat"])) == case["result"]


@pytest.mark.parametrize("case", GOLDEN["bound"], ids=lambda c: f"{c['corpus']}-{c['bound']}")
def test_bound_as_grewpy(case):
    c = load(case["corpus"])
    r = c.search(case["request"], clustering_keys=case.get("keys", []), bound=case["bound"])
    assert ordered(r) == case["result"] if case.get("keys") else r == case["result"]


@pytest.mark.parametrize("case", GOLDEN["graphs"], ids=lambda c: c["config"])
def test_graphs_as_grewpy(case):
    c = load(case["corpus"], case["config"])
    assert {sid: c.get(sid).json_data() for sid in c.get_sent_ids()} == case["graphs"]
    assert {sid: [[n, e, s] for n, e, s in c.get(sid).triples()] for sid in c.get_sent_ids()} == case["triples"]
    assert [g.json_data() for g in c[0:2]] == [case["graphs"][s] for s in c.get_sent_ids()[0:2]]
    assert c[-1].json_data() == case["graphs"][c.get_sent_ids()[-1]]


@pytest.mark.parametrize("case", GOLDEN["conll"], ids=lambda c: c["config"])
def test_to_conll_as_grewpy(case):
    assert load(case["corpus"], case["config"]).to_conll() == case["text"]


@pytest.mark.parametrize("case", GOLDEN["feature_values"], ids=lambda c: c["config"])
def test_feature_values_as_grewpy(case):
    c = load(case["corpus"], case["config"])
    assert c.count_feature_values() == case["default"]
    assert c.count_feature_values(include=["upos", "Case"]) == case["include"]
    assert c.count_feature_values(exclude=["form"]) == case["exclude"]


def test_corpus_from_graphs(corpus):
    graphs = [corpus.get(s) for s in corpus.get_sent_ids()]
    from_list = udgrep.Corpus(graphs)
    assert from_list.get_sent_ids() == ["0", "1", "2"]
    q = "pattern { e: X -[nsubj]-> Y }"
    renamed = {"s1": "0", "s2": "1", "s3": "2"}
    assert from_list.search(q) == [dict(m, sent_id=renamed[m["sent_id"]]) for m in corpus.search(q)]
    from_dict = udgrep.Corpus({"x": graphs[0], "y": graphs[2]})
    assert from_dict.get_sent_ids() == ["x", "y"]
    assert from_dict.get("x").meta == {"sent_id": "s1"}


def test_configs():
    for name in ("ud", "sud", "sequoia", "basic"):
        udgrep.set_config(name)
    udgrep.set_config("ud")
    with pytest.raises(ValueError):
        udgrep.set_config("xyz")


def test_runtime_error_like_grew():
    c = load("features.conllu")
    with pytest.raises(ValueError, match="must be numeric"):
        c.search("pattern { X [T]; X.T > 1 }")


def test_deco_numbers_matches(corpus):
    r = corpus.search("pattern { X [upos=NOUN] }", deco=True)
    assert [m["deco"] for m in r] == [5, 4, 3, 2, 1]


def test_timeout_gives_a_list(corpus):
    assert corpus.search("pattern { X [upos=NOUN] }", timeout=10) == corpus.search("pattern { X [upos=NOUN] }")
