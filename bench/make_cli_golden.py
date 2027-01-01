"""Record what `grew grep` and `grew count` print, for tests/cli.rs.

  python bench/make_cli_golden.py OUT.json

Each case runs in tests/data with grew from PATH or ~/.opam/grew/bin.
"""
import json
import os
import subprocess
import sys

GREW = os.path.expanduser("~/.opam/grew/bin/grew")
DATA = os.path.join(os.path.dirname(__file__), "..", "tests", "data")
CASES = [
    ["grep", "-request", "pattern { X [upos=VERB] }", "-i", "small.conllu"],
    ["grep", "-request", "pattern { e: X -[nsubj]-> Y }", "-i", "small.conllu", "-key", "X.lemma"],
    ["grep", "-request", "pattern { X [upos=NOUN] }", "-i", "small.conllu", "-key", "X.Case", "-key", "X.Gender"],
    ["grep", "-request", "pattern { e: X -> Y; f: Y -> Z }", "-i", "features.conllu"],
    ["grep", "-request", "pattern { N [upos=NOUN]; A [upos=ADJ]; N -[amod]-> A }", "-i", "course.conllu", "-key", "N.lemma"],
    ["grep", "-request", "pattern { e: X -> Y }", "-i", "labels.conllu", "-config", "sud", "-key", "e.label"],
    ["grep", "-request", "global { is_not_projective }", "-i", "features.conllu"],
    ["count", "-request", "pattern { X [upos=NOUN] }", "-request", "pattern { X [upos=VERB] }", "-i", "small.conllu"],
    ["count", "-request", "pattern { X [upos=NOUN] }", "-request", "pattern { X [upos=VERB] }", "-i", "small.conllu", "-key", "X.Case", "-key", "X.Gender"],
    ["count", "-request", "pattern { X [upos=NOUN] }", "-i", "small.conllu", "-i", "features.conllu"],
    ["count", "-request", "pattern { N [upos=NOUN] }", "-i", "course.conllu", "-key", "N.lemma", "-key", "N.Case"],
    ["count", "-request", "pattern { e: X -> Y }", "-i", "features.conllu", "-key", "e.label", "-key", "X.upos"],
    ["count", "-request", "pattern { X [] }", "-i", "features.conllu", "-key", "X.__out__"],
    ["grep", "-request", "pattern { X [upos=X }", "-i", "small.conllu"],
    ["grep", "-request", "pattern { X [upos=NOUN] }", "-request", "pattern { X [upos=VERB] }", "-i", "small.conllu"],
]
out = []
for args in CASES:
    r = subprocess.run([GREW] + args, cwd=DATA, capture_output=True, text=True)
    out.append({"args": args, "status": r.returncode, "stdout": r.stdout if r.returncode == 0 else None})
json.dump(out, open(sys.argv[1], "w", encoding="utf-8"), ensure_ascii=False, indent=1)
print(len(out), "cases recorded")
