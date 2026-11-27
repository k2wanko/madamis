import json
import sys
from pathlib import Path

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import average_precision_score, roc_auc_score
from sklearn.preprocessing import StandardScaler

ROOT = Path(__file__).resolve().parent
REGULARIZATION = [0.0003, 0.003, 0.03]


def load(directory, split):
    states = np.load(directory / f"{split}-states.npy").astype(np.float32)
    return states, np.load(directory / f"{split}-labels.npy"), np.load(directory / f"{split}-p.npy")


def best_f1_threshold(scores, labels):
    best = (0.0, 0.0)
    for threshold in np.unique(scores):
        predicted = scores >= threshold
        tp = (predicted & labels).sum()
        if tp == 0:
            continue
        precision = tp / predicted.sum()
        recall = tp / labels.sum()
        best = max(best, (2 * precision * recall / (precision + recall), threshold))
    return best[1]


def at(scores, labels, threshold):
    predicted = scores >= threshold
    tp = int((predicted & labels).sum())
    fp = int((predicted & ~labels).sum())
    precision = tp / (tp + fp) if tp + fp else 0.0
    recall = tp / int(labels.sum())
    f1 = 2 * precision * recall / (precision + recall) if precision + recall else 0.0
    return {"tp": tp, "fp": fp, "precision": precision, "recall": recall, "f1": f1}


def main():
    directory = Path(sys.argv[1])
    train, train_labels, _ = load(directory, "train")
    val, val_labels, val_p = load(directory, "val")
    test, test_labels, test_p = load(directory, "test")
    report = {"output": {"val_auroc": roc_auc_score(val_labels, val_p), "test_auroc": roc_auc_score(test_labels, test_p), "test_ap": average_precision_score(test_labels, test_p), **at(test_p, test_labels, best_f1_threshold(val_p, val_labels))}, "layers": []}
    print(json.dumps(report["output"]))
    for layer in range(train.shape[1]):
        scaler = StandardScaler().fit(train[:, layer])
        fitted = []
        for strength in REGULARIZATION:
            model = LogisticRegression(C=strength, max_iter=2000, class_weight="balanced").fit(scaler.transform(train[:, layer]), train_labels)
            fitted.append((roc_auc_score(val_labels, model.decision_function(scaler.transform(val[:, layer]))), strength, model))
        val_auroc, strength, model = max(fitted, key=lambda item: item[0])
        val_scores = model.decision_function(scaler.transform(val[:, layer]))
        test_scores = model.decision_function(scaler.transform(test[:, layer]))
        entry = {"layer": layer, "c": strength, "val_auroc": val_auroc, "test_auroc": roc_auc_score(test_labels, test_scores), "test_ap": average_precision_score(test_labels, test_scores), **at(test_scores, test_labels, best_f1_threshold(val_scores, val_labels))}
        report["layers"].append(entry)
        print(json.dumps(entry), flush=True)
        np.save(directory / f"test-probe-{layer}.npy", test_scores)
    (ROOT / "report.json").write_text(json.dumps(report, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
