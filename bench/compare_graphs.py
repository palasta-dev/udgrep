"""Check that udgrep's corpus.get() graphs and corpus methods give what grewpy gives.

  python bench/compare_graphs.py [--config CONFIG] CORPUS.conllu
"""
import contextlib
import io
import os
import sys

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):
    import grewpy

import udgrep


def main(argv):
    config = "ud"
    if argv[:1] == ["--config"]:
        config, argv = argv[1], argv[2:]
    text = open(argv[0], encoding="utf-8").read()
    grewpy.set_config(config)
    udgrep.set_config(config)
    with contextlib.redirect_stdout(io.StringIO()):
        g = grewpy.Corpus(text)
    u = udgrep.Corpus(text)
    bad = 0
    checks = {
        "len": lambda c: len(c),
        "sent ids": lambda c: c.get_sent_ids(),
        "iter": lambda c: list(c),
        "first by index": lambda c: c[0].json_data(),
        "last by index": lambda c: c[-1].json_data(),
        "slice": lambda c: [x.json_data() for x in c[1:3]],
        "get_all keys": lambda c: list(c.get_all()),
    }
    for name, f in checks.items():
        a, b = f(g), f(u)
        if a != b:
            bad += 1
            print(f"DIFFERENT {name}\n  grew:   {repr(a)[:300]}\n  udgrep: {repr(b)[:300]}")
    for sid in g.get_sent_ids():
        a, b = g.get(sid), u.get(sid)
        for what, x, y in [("json", a.json_data(), b.json_data()), ("triples", a.triples(), b.triples()),
                           ("order", a.order, b.order), ("meta", a.meta, b.meta), ("len", len(a), len(b))]:
            if x != y:
                bad += 1
                print(f"DIFFERENT {sid} {what}\n  grew:   {repr(x)[:400]}\n  udgrep: {repr(y)[:400]}")
    print(f"{len(g)} sentences, {bad} differences")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
