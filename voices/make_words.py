"""Makes kitten-nano/words.txt, the one sorted word list DeepDive's voice reads, from three pronunciation lists.

    python make_words.py us_gold.json us_silver.json cmu_misaki_us.json words.txt

The first two come from misaki 0.9.4 (Apache-2.0), the third from KittenML/kitten-tts-2-nano (Apache-2.0, after CMUdict).
A line is: word, tab, sounds. Other sounds for other uses follow as ";VERB=...". An empty one means: spell it out.
"~" marks words only the third list has; they are used last, because its sounds fit less well.
"""
import json, sys

gold, silver, cmu = (json.load(open(p, encoding="utf-8")) for p in sys.argv[1:4])
words = {k: "~" + v for k, v in cmu.items()}
words |= silver
for k, v in gold.items():
    words[k] = v if isinstance(v, str) else ";".join([v["DEFAULT"], *(f"{t}={s or ''}" for t, s in v.items() if t != "DEFAULT")])
lines = sorted(f"{k}\t{v}".encode() for k, v in words.items() if k and not set(k) & set("\t\n") and "\n" not in v)
open(sys.argv[4], "wb").write(b"\n".join(lines) + b"\n")
print(len(lines), "words")
