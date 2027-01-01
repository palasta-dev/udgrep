# Not done yet

Grew features udgrep doesn't have, and known differences from Grew.

## Graph rewriting

- Commands, rules, strategies, packages and GRS files (`grew transform`, grewpy's `Rule`, `GRS`, `Corpus.apply` and `run`), and lexicons, which only rules can use. A request that names a lexicon fails, as it does in Grew.

## Output

- `deco=True` numbers matches from 1. grewpy numbers them from a counter that keeps growing across calls, so only the order agrees.
- `timeout` returns the matches found in time, as grewpy does. udgrep finds more in the same time.
- Error messages differ from Grew's in wording for most errors. udgrep rejects the same requests.
- `Graph.to_conll()` and `Corpus.to_conll()` write what Grew writes for graphs read from CoNLL-U. Graphs built by hand may come out differently.

## Speed

- `search` and `search_many` spend most of their time building Python dicts. A lazier result type, or returning tuples, would make them much faster.
