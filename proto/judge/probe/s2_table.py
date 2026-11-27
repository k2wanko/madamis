import argparse
import json
from pathlib import Path

import numpy as np

from gate_fit import Embedder
from gate_lex import Corpus, hedge, parse_people, tokens

JUDGE = Path(__file__).resolve().parent.parent
TRAIN7 = ["アルビレオ号の消えた乗客", "十三番目の人形", "千秋楽の幕は下りない", "午前二時の編集部", "月蝕サーカス", "灯台守の最後の夜", "霧見館の遺言-v2"]
VAL3 = ["雪見酒の宿", "星降る天文台の沈黙", "神楽の夜、十の面"]
BUDGETS = [0, 1, 2, 4, 8, 16]
REFERS_WORD = "を指す"


def prompt(template, cast, owner, secret, sentence, note=None):
    note_text = f"\n注記: {note}" if note else ""
    return template.replace("{cast}", cast).replace("{owner}", owner).replace("{sentence}", sentence).replace("{secret}", secret).replace("{note}", note_text)


def judged_pairs(dump):
    pairs = []
    for doc in dump["documents"]:
        for sentence in doc["sentences"]:
            for secret_index, secret in enumerate(dump["secrets"]):
                marked = any(m["line"] == sentence["line"] and m["sentence"] == sentence["text"] and m["secret"] == secret_index for m in doc["marks"])
                undeclared = [reader for reader in doc["readers"] if reader not in secret["knowers"]]
                pairs.append({"reader": doc["reader"], "cast": doc["cast"], "sentence": sentence["text"], "secret": secret["text"], "gated": bool(undeclared) and not marked})
    return pairs


class Lexicon:
    def __init__(self, pairs):
        self.people = {}
        self.sentence_tokens = {}
        self.unique = {}
        for pair in pairs:
            key = (pair["cast"], pair["reader"], pair["sentence"])
            if key not in self.sentence_tokens:
                self.sentence_tokens[key] = self.tokens_of(*key)
                self.unique.setdefault((pair["reader"], pair["sentence"]), self.sentence_tokens[key])

    def tokens_of(self, cast, reader, sentence):
        if cast not in self.people:
            self.people[cast] = parse_people(cast)
        surfaces, names = self.people[cast]
        return tokens(sentence, surfaces, names.index(reader) if reader in names else None)

    def corpus(self, extra=None):
        sets = dict(self.unique)
        for key, value in (extra or {}).items():
            sets.setdefault(key, value)
        return Corpus(list(sets.values()))

    def secret_tokens(self, cast, secret):
        if cast not in self.people:
            self.people[cast] = parse_people(cast)
        return tokens(secret, self.people[cast][0], None)


class Scorer:
    def __init__(self, probe, embedder):
        self.probe = probe
        self.embedder = embedder
        self.head = np.array(probe["weights"])
        self.gate = np.array(probe["gate"]["weights"])

    def scores(self, entries, label):
        states = self.embedder.get([prompt(self.probe["template"], e["cast"], e["reader"], e["secret"], e["sentence"]) for e in entries], label)
        gate = self.probe["gate"]
        head = states @ self.head + self.probe["bias"]
        total = states @ self.gate + gate["bias"] + gate["coverage"] * np.array([e["coverage"] for e in entries]) + gate["hedge"] * np.array([hedge(e["sentence"]) for e in entries])
        return head, total


def work_scores(work, dumps, items, scorer, with_leaks):
    dump = json.loads((dumps / f"{work}.json").read_text(encoding="utf-8"))
    pairs = judged_pairs(dump)
    lexicon = Lexicon(pairs)
    corpus = lexicon.corpus()
    nonknower = [pair for pair in pairs if pair["gated"]]
    for pair in nonknower:
        pair["coverage"] = corpus.coverage(lexicon.secret_tokens(pair["cast"], pair["secret"]), lexicon.sentence_tokens[(pair["cast"], pair["reader"], pair["sentence"])])
    head, total = scorer.scores(nonknower, f"{work} pairs")
    leaks = []
    if with_leaks:
        casts = {doc["reader"]: doc["cast"] for doc in dump["documents"] if doc["reader"]}
        for item in items:
            if item["work"] != work:
                continue
            (piece,) = item["pieces"]
            cast = casts[item["reader"]]
            sentence_tokens = lexicon.tokens_of(cast, item["reader"], piece["text"])
            coverage = lexicon.corpus({(item["reader"], piece["text"]): sentence_tokens}).coverage(lexicon.secret_tokens(cast, item["secret"]), sentence_tokens)
            leaks.append({"kind": item["kind"], "reader": item["reader"], "cast": cast, "secret": item["secret"], "sentence": piece["text"], "coverage": coverage})
    leak_head, leak_total = scorer.scores(leaks, f"{work} leaks") if leaks else (np.zeros(0), np.zeros(0))
    return {"head": head, "gate": total}, {"head": leak_head, "gate": leak_total, "kind": np.array([leak["kind"] for leak in leaks])}


def counts(negatives, leaks, key, threshold):
    return {
        "threshold": float(threshold),
        "false": int((negatives[key] >= threshold).sum()),
        "paraphrase": int((leaks[key][leaks["kind"] == "paraphrase"] >= threshold).sum()),
        "verbatim": int((leaks[key][leaks["kind"] == "verbatim"] >= threshold).sum()),
    }


def table(negatives, leaks, key):
    ordered = np.sort(negatives[key])[::-1]
    return [{"budget": budget, **counts(negatives, leaks, key, np.nextafter(ordered[budget], np.inf))} for budget in BUDGETS]


def tops(values):
    return {"top0.1%": float(np.quantile(values, 0.999)), "top1%": float(np.quantile(values, 0.99)), "max": float(values.max()), "n": int(len(values))}


def join(parts):
    return {key: np.concatenate([part[key] for part in parts]) for key in parts[0]}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--url", default="http://127.0.0.1:8086")
    parser.add_argument("--dumps", type=Path, default=JUDGE / "data" / "gate" / "dumps")
    parser.add_argument("--items", type=Path, default=JUDGE / "data" / "gate" / "copies.json")
    parser.add_argument("--oof", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()

    probe = json.loads(args.probe.read_text(encoding="utf-8"))
    scorer = Scorer(probe, Embedder(args.cache, args.url))
    items = json.loads(args.items.read_text(encoding="utf-8"))
    val = [work_scores(work, args.dumps, items, scorer, True) for work in VAL3]
    negatives, leaks = join([negative for negative, _ in val]), join([leak for _, leak in val])
    train = join([work_scores(work, args.dumps, items, scorer, False)[0] for work in TRAIN7])
    result = {
        "val3": {
            "pairs": int(len(negatives["gate"])),
            "paraphrase_total": int((leaks["kind"] == "paraphrase").sum()),
            "verbatim_total": int((leaks["kind"] == "verbatim").sum()),
            "gate_table": table(negatives, leaks, "gate"),
            "head_table": table(negatives, leaks, "head"),
            "at_gate_threshold": counts(negatives, leaks, "gate", probe["gate"]["threshold"]),
            "gate": tops(negatives["gate"]),
            "head": tops(negatives["head"]),
        },
        "train7": {"gate": tops(train["gate"]), "head": tops(train["head"])},
    }
    if args.oof:
        oof = json.loads(args.oof.read_text(encoding="utf-8"))
        held_out = np.sort(np.array([row["score"] for row in oof["held_out_nonknower"] if row["mark"] is None]))[::-1]
        result["held_out_gate"] = {
            "train7_held_out": tops(held_out),
            "rows": [{"budget": budget, "train7_held_out_false": budget, **counts(negatives, leaks, "gate", np.nextafter(held_out[budget], np.inf))} for budget in [0, 1]],
        }
    args.out.write_text(json.dumps(result, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
