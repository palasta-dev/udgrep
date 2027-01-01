"""Record grewpy's output for test requests, so the Rust tests can check udgrep without grew.

  python bench/make_golden.py REQUESTS.json CORPUS.conllu OUT.json [--digest] [--config CONFIG]

--digest stores each request's match count and an FNV-1a hash of its matches instead of the
matches, to keep the file small for big corpora.
"""
import contextlib
import io
import json
import os
import sys

os.environ["PATH"] = os.path.expanduser("~/.opam/grew/bin") + os.pathsep + os.environ["PATH"]
with contextlib.redirect_stderr(io.StringIO()):
    import grewpy


def fnv1a64(data: bytes) -> str:
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


args = sys.argv[1:]
config = "ud"
if "--config" in args:
    i = args.index("--config")
    config = args[i + 1]
    del args[i : i + 2]
digest = "--digest" in args
args = [a for a in args if a != "--digest"]
requests = json.load(open(args[0], encoding="utf-8"))
grewpy.set_config(config)
with contextlib.redirect_stdout(io.StringIO()):
    corpus = grewpy.Corpus(open(args[1], encoding="utf-8").read())
out = {}
for name, q in requests.items():
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            matches = corpus.search(grewpy.Request(q))
    except Exception:  # noqa: BLE001
        out[name] = {"request": q, "error": True}
        continue
    if digest:
        # Must match serde_json::to_string of the parsed matches: sorted keys, no spaces.
        text = json.dumps(matches, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        out[name] = {"request": q, "count": len(matches), "fnv1a64": fnv1a64(text.encode("utf-8"))}
    else:
        out[name] = {"request": q, "matches": matches}
with open(args[2], "w", encoding="utf-8") as f:
    json.dump(out, f, ensure_ascii=False, indent=1)
    f.write("\n")
print(len(out), "requests recorded")
