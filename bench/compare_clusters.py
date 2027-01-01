"""Check that udgrep clusters matches as grewpy does.

  python bench/compare_clusters.py [--config CONFIG] CASES.json CORPUS.conllu

CASES.json maps a name to [request, [clustering keys]]. For each case this compares count and
search, flat and nested, and the `bound` and `deco` options, order included, or that both
reject it.
"""
import contextlib
import io
import json
import os
import sys

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):
    import grewpy

import udgrep


def run(f):
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            return f(), None
    except Exception as e:  # noqa: BLE001
        return None, " ".join(str(e).split())[-160:] or repr(e)


def matches_in(r):
    if isinstance(r, dict):
        for v in r.values():
            yield from matches_in(v)
    elif isinstance(r, list):
        yield from r


def renumber_deco(r):
    """grewpy numbers `deco` from a counter that runs across calls: start it at 1."""
    ms = list(matches_in(r))
    if ms and all("deco" in m for m in ms):
        low = min(m["deco"] for m in ms)
        for m in ms:
            m["deco"] -= low - 1
    return r


def main(argv):
    config = "ud"
    if argv[:1] == ["--config"]:
        config, argv = argv[1], argv[2:]
    cases = json.load(open(argv[0], encoding="utf-8"))
    text = open(argv[1], encoding="utf-8").read()
    grewpy.set_config(config)
    udgrep.set_config(config)
    with contextlib.redirect_stdout(io.StringIO()):
        g = grewpy.Corpus(text)
    u = udgrep.Corpus(text)
    bad = ok = rejected = 0
    for name, (q, keys) in cases.items():
        variants = [
            ("count", lambda c, R: c.count(R(q), clustering_keys=keys)),
            ("count nested", lambda c, R: c.count(R(q), clustering_keys=keys, flat=False)),
            ("search", lambda c, R: c.search(R(q), clustering_keys=keys)),
            ("search nested", lambda c, R: c.search(R(q), clustering_keys=keys, flat=False)),
            ("search bound 3", lambda c, R: c.search(R(q), clustering_keys=keys, bound=3)),
            ("search deco", lambda c, R: renumber_deco(c.search(R(q), clustering_keys=keys, deco=True))),
        ]
        for vname, f in variants:
            gr, ge = run(lambda: f(g, grewpy.Request))
            ur, ue = run(lambda: f(u, udgrep.Request))
            if ge or ue:
                if ge and ue:
                    rejected += 1
                else:
                    bad += 1
                    print(f"ERROR MISMATCH {name} / {vname}: {q} {keys}\n  grew:   {ge}\n  udgrep: {ue}")
            elif repr(gr) == repr(ur):  # dict order too
                ok += 1
            else:
                bad += 1
                print(f"DIFFERENT {name} / {vname}: {q} {keys}\n  grew:   {repr(gr)[:300]}\n  udgrep: {repr(ur)[:300]}")
    print(f"{len(cases)} cases: {ok} same, {rejected} both reject, {bad} differ")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
