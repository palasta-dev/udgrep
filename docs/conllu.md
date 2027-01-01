# How CoNLL-U is read

udgrep reads CoNLL-U the way Grew does, so results match. Here is what that means in detail:

- Each sentence gets an extra node `0` with `form=__0__`, the source of the `root` edge. `X []` matches it.
- Node features are `form`, `textform`, `wordform`, `lemma`, `upos`, `xpos`, FEATS and MISC. `_` means "not set". A MISC feature named like a UD feature is `__MISC__name`. A MISC column that isn't `key=value` pairs is `__RAW_MISC__`.
- Empty nodes (`8.1`) are nodes in their place in the order, with `wordform=__EMPTY__`, reached only by DEPS edges.
- Every DEPS pair is its own enhanced edge, even when it repeats the basic edge. So when DEPS copies HEAD/DEPREL, `X -> Y` and `X -[1=nsubj]-> Y` give each match twice, and `X -[nsubj]-> Y` gives it once. Enhanced edges have the feature `enhanced=yes` and the compact label `E:nsubj`.
- `obj:a:b` is `1=obj, 2=a:b`: a label splits at its first `:` only.
- The sequoia and basic configs refuse a DEPS column, as Grew does.
- An unnamed edge clause between two nodes that are already matched only has to exist. It doesn't multiply the matches.
- `re"..."` uses OCaml Str syntax: `\(`, `\)`, `\|` for groups and alternatives, and `(`, `)`, `|` as plain characters. `/.../` uses Perl syntax without lookaround or back references. Both match bytes, so `.` is one byte of a Cyrillic letter, and `/.../i` doesn't fold Cyrillic case. A value matches when the first match from its start reaches its end, so `a\|ab` doesn't match `ab`.
- Results come sentence by sentence, last sentence first, and within a sentence in the order Grew's search finds them.
