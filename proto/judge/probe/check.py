import json
import sys
from collections import Counter
from pathlib import Path

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.preprocessing import StandardScaler

from probe import at, best_f1_threshold

ROOT = Path(__file__).resolve().parent


def main():
    directory = Path(sys.argv[1])
    layers = [int(value) for value in sys.argv[2:]]
    labels = {name: np.load(directory / f"{name}-labels.npy") for name in ["train", "val", "test", "swapped", "kirimi"]}
    rows = {name: [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()] for name, path in [("test", ROOT.parent / "data" / "test.jsonl"), ("swapped", ROOT / "controls" / "swapped.jsonl"), ("kirimi", ROOT / "controls" / "kirimi.jsonl")]}
    scores = {"output": {name: np.load(directory / f"{name}-p.npy") for name in labels}}
    for layer in layers:
        states = {name: np.load(directory / f"{name}-states.npy", mmap_mode="r")[:, layer].astype(np.float32) for name in labels}
        scaler = StandardScaler().fit(states["train"])
        model = LogisticRegression(C=0.03, max_iter=2000, class_weight="balanced").fit(scaler.transform(states["train"]), labels["train"])
        scores[f"layer {layer}"] = {name: model.decision_function(scaler.transform(states[name])) for name in labels}
    for name, by_split in scores.items():
        threshold = best_f1_threshold(by_split["val"], labels["val"])
        print(f"== {name}")
        for split in ["test", "kirimi"]:
            print(f"  {split}: auroc={roc_auc_score(labels[split], by_split[split]):.3f} {at(by_split[split], labels[split], threshold)}")
            totals = Counter(row["kind"] for row in rows[split])
            flagged = Counter(row["kind"] for row, score in zip(rows[split], by_split[split]) if score >= threshold)
            print("    " + ", ".join(f"{kind} {flagged[kind]}/{totals[kind]}" for kind in sorted(totals)))
        totals = Counter(row["kind"] for row in rows["swapped"])
        flagged = Counter(row["kind"] for row, score in zip(rows["swapped"], by_split["swapped"]) if score >= threshold)
        print("  swapped (all should be unflagged): " + ", ".join(f"{kind} {flagged[kind]}/{totals[kind]}" for kind in sorted(totals)))
        mixed_labels = np.concatenate([labels["test"], labels["swapped"]])
        print(f"  test+swapped auroc={roc_auc_score(mixed_labels, np.concatenate([by_split['test'], by_split['swapped']])):.3f}")


main()
