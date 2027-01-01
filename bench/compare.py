"""Check that udgrep gives the same output as grewpy.

  python bench/compare.py [--config ud|sud|sequoia|basic] QUERIES.json CORPUS.conllu [...]

QUERIES.json maps a name to a request. grewpy and its grewpy_backend must be installed (the
backend found on PATH, or in ~/.opam/grew/bin). For each request this compares the list of
matches exactly (order included), then as a multiset, and whether both reject the request.
"""
import collections
import contextlib
import io
import json
import os
import sys

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):  # grewpy prints its port on import
    import grewpy

import udgrep


def key(m):
    return json.dumps(m, sort_keys=True, ensure_ascii=False)


def run(search, q):
    try:
        return search(q), None
    except Exception as e:  # noqa: BLE001 - both libraries raise their own error types
        return None, str(e).strip().splitlines()[-1][:200] if str(e).strip() else repr(e)


def main(argv):
    config = "ud"
    if argv[:1] == ["--config"]:
        config, argv = argv[1], argv[2:]
    queries = json.load(open(argv[0], encoding="utf-8"))
    text = "".join(open(p, encoding="utf-8").read().rstrip("\n") + "\n\n" for p in argv[1:])
    grewpy.set_config(config)
    udgrep.set_config(config)
    g = grewpy.Corpus(text)
    u = udgrep.Corpus(text)
    stats = collections.Counter()
    for name, q in queries.items():
        gr, ge = run(lambda r: g.search(grewpy.Request(r)), q)
        ur, ue = run(lambda r: u.search(udgrep.Request(r)), q)
        if ge or ue:
            if ge and ue:
                stats["both reject"] += 1
            else:
                stats["error mismatch"] += 1
                print(f"ERROR MISMATCH {name}\n  grew:   {ge}\n  udgrep: {ue}")
            continue
        stats["matches"] += len(gr)
        if gr == ur:
            stats["identical"] += 1
            continue
        if collections.Counter(map(key, gr)) == collections.Counter(map(key, ur)):
            stats["same matches, other order"] += 1
            print(f"ORDER {name}: {q}")
            continue
        stats["different"] += 1
        gc, uc = collections.Counter(map(key, gr)), collections.Counter(map(key, ur))
        print(f"DIFFERENT {name}: grew {len(gr)}, udgrep {len(ur)}\n  {q}")
        for k in list((gc - uc).elements())[:3]:
            print("  only grew:  ", k)
        for k in list((uc - gc).elements())[:3]:
            print("  only udgrep:", k)
    print(f"{len(queries)} requests on {len(u)} sentences, {stats['matches']} matches")
    for k in ("identical", "same matches, other order", "different", "both reject", "error mismatch"):
        print(f"  {k}: {stats[k]}")
    return 1 if stats["different"] or stats["error mismatch"] else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
