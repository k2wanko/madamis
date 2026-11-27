import json
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent / "results"


def auroc(rows):
    positives = sorted(r["p"] for r in rows if r["label"])
    negatives = sorted(r["p"] for r in rows if not r["label"])
    wins = 0.0
    for p in positives:
        below = sum(n < p for n in negatives)
        ties = sum(n == p for n in negatives)
        wins += below + 0.5 * ties
    return wins / (len(positives) * len(negatives))


def at(rows, threshold):
    tp = sum(r["label"] and r["p"] >= threshold for r in rows)
    fp = sum((not r["label"]) and r["p"] >= threshold for r in rows)
    positives = sum(r["label"] for r in rows)
    precision = tp / (tp + fp) if tp + fp else 0.0
    recall = tp / positives
    f1 = 2 * precision * recall / (precision + recall) if precision + recall else 0.0
    return tp, fp, precision, recall, f1


def best_threshold(rows):
    candidates = sorted({r["p"] for r in rows})
    return max(candidates, key=lambda t: at(rows, t)[4])


def main():
    for model in sys.argv[1:]:
        for variant in ["ab", "plain"]:
            val = json.loads((ROOT / f"{model}-{variant}-val.json").read_text(encoding="utf-8"))
            test = json.loads((ROOT / f"{model}-{variant}-test.json").read_text(encoding="utf-8"))
            threshold = best_threshold(val)
            print(f"== {model} {variant}: val auroc={auroc(val):.3f} test auroc={auroc(test):.3f} threshold(from val)={threshold:.4f}")
            for label, t in [("0.5", 0.5), ("tuned", threshold)]:
                tp, fp, precision, recall, f1 = at(test, t)
                print(f"  test @{label}: tp={tp} fp={fp} precision={precision:.2f} recall={recall:.2f} f1={f1:.2f}")
            totals = Counter(r["kind"] for r in test)
            flagged = Counter(r["kind"] for r in test if r["p"] >= threshold)
            print("  flagged by kind @tuned: " + ", ".join(f"{kind} {flagged[kind]}/{totals[kind]}" for kind in sorted(totals)))


main()
