import json
import sys
from pathlib import Path

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.preprocessing import StandardScaler

from embed import TEMPLATE
from probe import at, best_f1_threshold


def main():
    directory, target, model_name = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
    states = {name: np.load(directory / f"{name}-states.npy").astype(np.float64) for name in ["train", "val", "test", "swapped", "kirimi"]}
    labels = {name: np.load(directory / f"{name}-labels.npy") for name in states}
    scaler = StandardScaler().fit(states["train"])
    model = LogisticRegression(C=0.03, max_iter=5000, class_weight="balanced").fit(scaler.transform(states["train"]), labels["train"])
    weights = model.coef_[0] / scaler.scale_
    bias = float(model.intercept_[0] - (weights * scaler.mean_).sum())
    scores = {name: states[name] @ weights + bias for name in states}
    threshold = float(best_f1_threshold(scores["val"], labels["val"]))
    for name in ["val", "test", "kirimi"]:
        print(name, f"auroc={roc_auc_score(labels[name], scores[name]):.4f}", at(scores[name], labels[name], threshold))
    print("swapped flagged", int((scores["swapped"] >= threshold).sum()), "/", len(scores["swapped"]))
    target.write_text(json.dumps({"model": model_name, "template": TEMPLATE, "weights": weights.tolist(), "bias": bias, "threshold": threshold}, ensure_ascii=False), encoding="utf-8")
    np.save(directory / "test-scores.npy", scores["test"])


if __name__ == "__main__":
    main()
