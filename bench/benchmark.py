"""Time udgrep against grewpy on the same requests and corpus.

  python bench/benchmark.py QUERIES.json CORPUS.conllu [--copies N] [--repeat R]

--copies N repeats the corpus N times (with new sent_ids) to time a bigger corpus.
Reports the median of R runs for: loading the corpus, running every request one by one, and
(udgrep only) running them all with search_many on every core. Also checks that both give the
same number of matches.
"""
import argparse
import contextlib
import io
import json
import os
import re
import statistics
import time

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):
    import grewpy

import udgrep


def timed(f, repeat):
    times, out = [], None
    for _ in range(repeat):
        t = time.perf_counter()
        out = f()
        times.append(time.perf_counter() - t)
    return statistics.median(times), out


def scale(text, copies):
    if copies == 1:
        return text
    parts = []
    for i in range(copies):
        parts.append(re.sub(r"^# sent_id = (.*)$", rf"# sent_id = \1-c{i}", text, flags=re.M))
    return "".join(p.rstrip("\n") + "\n\n" for p in parts)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("queries")
    ap.add_argument("corpus")
    ap.add_argument("--copies", type=int, default=1)
    ap.add_argument("--repeat", type=int, default=3)
    a = ap.parse_args()
    queries = json.load(open(a.queries, encoding="utf-8"))
    text = scale(open(a.corpus, encoding="utf-8").read(), a.copies)
    tokens = sum(1 for line in text.splitlines() if line[:1].isdigit())

    grewpy.set_config("ud")
    g_load, g = timed(lambda: grewpy.Corpus(text), a.repeat)
    u_load, u = timed(lambda: udgrep.Corpus(text), a.repeat)

    g_search, g_res = timed(lambda: {k: g.search(grewpy.Request(q)) for k, q in queries.items()}, a.repeat)
    u_search, u_res = timed(lambda: {k: u.search(q) for k, q in queries.items()}, a.repeat)
    u_many, u_many_res = timed(lambda: u.search_many(queries), a.repeat)
    g_count, _ = timed(lambda: [g.count(grewpy.Request(q)) for q in queries.values()], a.repeat)
    u_count, _ = timed(lambda: [u.count(q) for q in queries.values()], a.repeat)

    same = all(g_res[k] == u_res[k] == u_many_res[k] for k in queries)
    n = sum(len(v) for v in g_res.values())
    print(f"{len(queries)} requests, {len(u)} sentences, {tokens} tokens, {n} matches, "
          f"outputs {'identical' if same else 'DIFFER'}; median of {a.repeat} runs\n")
    rows = [
        ("load corpus", g_load, u_load),
        ("search, one request at a time", g_search, u_search),
        ("count, one request at a time", g_count, u_count),
        (f"search_many ({os.cpu_count()} threads)", None, u_many),
        ("load + search", g_load + g_search, u_load + u_search),
    ]
    print(f"| {'step':<34} | {'grewpy':>9} | {'udgrep':>9} | {'speed-up':>8} |")
    print(f"|{'-' * 36}|{'-' * 10}:|{'-' * 10}:|{'-' * 9}:|")
    for name, gt, ut in rows:
        gs = f"{gt:.3f} s" if gt is not None else "-"
        sp = f"{g_search / ut:.0f}x" if gt is None else f"{gt / ut:.0f}x"
        print(f"| {name:<34} | {gs:>9} | {ut:.3f} s | {sp:>8} |")
    print("\n(search_many's speed-up is against grewpy's one-at-a-time search)")


if __name__ == "__main__":
    main()
