import json
import sys
from pathlib import Path

import numpy as np

from notes import confirmations, noted
from probe import best_f1_threshold

UNSURE_RATE = 0.01
ROOT = Path(__file__).resolve().parent
SOURCES = {"val": ROOT.parent / "data" / "val.jsonl", "test": ROOT.parent / "data" / "test.jsonl", "kirimi": ROOT / "controls" / "kirimi.jsonl", "swapped": ROOT / "controls" / "swapped.jsonl"}


def read(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def levels(scores, tells, unsure):
    return [int((scores >= tells).sum()), int(((scores < tells) & (scores >= unsure)).sum()), int((scores < unsure).sum())]


def main():
    run = Path(sys.argv[1])
    rows = {name: read(SOURCES[name]) for name in ["val", "test", "kirimi", "swapped"]}
    rows["test-thin"] = rows["test"]
    rows["notes-test"] = noted(rows["test"], 0, negatives_rate=0.3)
    rows["confirm"] = confirmations()
    scores = {name: np.load(run / f"{name}-scores.npy") for name in rows}
    val_labels = np.array([row["label"] for row in rows["val"]])
    tells = float(best_f1_threshold(scores["val"], val_labels))
    unsure = min(tells, float(np.quantile(scores["val"][~val_labels], max(0.0, 1 - UNSURE_RATE - float((scores["val"][~val_labels] >= tells).mean())))))
    print(f"thresholds tells={tells:.2f} unsure={unsure:.2f}  columns: [tells, unsure, no]")
    for name in ["val", "test", "test-thin", "kirimi", "swapped"]:
        labels = np.array([row["label"] for row in rows[name]])
        print(f"{name}: positives {levels(scores[name][labels], tells, unsure)} negatives {levels(scores[name][~labels], tells, unsure)}")
    for name in ["notes-test", "confirm"]:
        kinds = sorted({(row["kind"], row["label"]) for row in rows[name]})
        for kind, label in kinds:
            chosen = np.array([row["kind"] == kind and row["label"] == label for row in rows[name]])
            print(f"{name} {kind} expected={'tells' if label else 'no'}: {levels(scores[name][chosen], tells, unsure)}")
    if "--list" in sys.argv:
        for row, score in zip(rows["confirm"], scores["confirm"]):
            level = "tells" if score >= tells else "unsure" if score >= unsure else "no"
            wrong = (level == "tells") != row["label"]
            print(f"{'NG' if wrong else 'ok'} {level:6} {score:7.2f} {row['kind']:13} {row['sentence']} / {row['note']}")


main()
