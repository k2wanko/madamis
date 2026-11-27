import argparse
import hashlib
import json
import sqlite3
import sys
from pathlib import Path

import numpy as np

DATA = Path(__file__).resolve().parent
sys.path.insert(0, str(DATA.parent / "probe"))

from gate_fit import build_pairs, render

LABELING = DATA / "labeling"


def nobody_knows(row):
    return not any(reader in row["knowers"] for reader in row["readers"])


def scored_pairs(dumps, probe, cache):
    template = probe["template"]
    weights = np.array(probe["weights"])
    db = sqlite3.connect(str(cache))
    rows, _, _ = build_pairs(dumps)
    rows = [row for row in rows if row["reader"] and nobody_knows(row)]
    for row in rows:
        text = render(template, row["reader"], row["cast"], row["secret"], row["sentence"])
        found = db.execute("select v from e where k = ?", (hashlib.sha1(text.encode("utf-8")).hexdigest(),)).fetchone()
        if found is None:
            raise SystemExit(f"missing embedding for {row['scenario']} doc {row['doc']} sentence {row['sentence_index']} secret {row['secret_index']}")
        row["score"] = float(np.frombuffer(found[0], dtype=np.float32) @ weights + probe["bias"])
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dumps", type=Path, default=DATA / "gate" / "dumps")
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--top", type=int, default=80)
    parser.add_argument("--out-prefix", default="mined-real")
    args = parser.parse_args()

    probe = json.loads(args.probe.read_text(encoding="utf-8"))
    rows = scored_pairs(args.dumps, probe, args.cache)
    questions = []
    keys = {}
    for scenario in sorted({row["scenario"] for row in rows}):
        members = sorted((row for row in rows if row["scenario"] == scenario), key=lambda row: -row["score"])
        seen = set()
        picked = []
        for row in members:
            if row["sentence"] in seen:
                continue
            seen.add(row["sentence"])
            picked.append(row)
            if len(picked) >= args.top:
                break
        for row in picked:
            qid = f"m{len(questions) + 1:04d}"
            questions.append({"id": qid, "reader": row["reader"], "secret": row["secret"], "sentence": row["sentence"], "cast": row["cast"]})
            keys[qid] = {"scenario": scenario, "doc": row["doc"], "sentence_index": row["sentence_index"], "secret_index": row["secret_index"], "reader": row["reader"], "score": round(row["score"], 4)}
        print(f"{scenario}: pairs {len(members)} picked {len(picked)} score range {picked[-1]['score']:.2f}..{picked[0]['score']:.2f}")
    LABELING.mkdir(exist_ok=True)
    (LABELING / f"{args.out_prefix}.items.json").write_text(json.dumps({"questions": questions}, ensure_ascii=False, indent=1), encoding="utf-8")
    (LABELING / f"{args.out_prefix}.keys.json").write_text(json.dumps(keys, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"questions {len(questions)}")


if __name__ == "__main__":
    main()
