import json
import sys
from pathlib import Path

import numpy as np
import torch
from sentence_transformers import SentenceTransformer
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.preprocessing import StandardScaler

from eg2 import JOINT, SOURCES

PREFIX = "task: classification | query: "
BATCH = 64


def pooled_states(model, texts):
    inner = model[0].model
    means, lasts = [], []
    order = sorted(range(len(texts)), key=lambda index: len(texts[index]))
    for start in range(0, len(order), BATCH):
        chosen = order[start : start + BATCH]
        features = model.tokenize([PREFIX + texts[index] for index in chosen])
        ids, mask = features["input_ids"].to("mps"), features["attention_mask"].to("mps")
        with torch.no_grad():
            output = inner(input_ids=ids, attention_mask=mask, output_hidden_states=True)
        weights = mask.unsqueeze(-1).float()
        last_index = mask.sum(dim=1) - 1
        rows = torch.arange(len(chosen), device="mps")
        means.append(torch.stack([(layer.float() * weights).sum(dim=1) / weights.sum(dim=1) for layer in output.hidden_states[:-1]], dim=1).cpu().numpy())
        lasts.append(torch.stack([layer.float()[rows, last_index] for layer in output.hidden_states[:-1]], dim=1).cpu().numpy())
    restore = np.argsort(order)
    return np.concatenate(means)[restore], np.concatenate(lasts)[restore]


def main():
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)
    model = SentenceTransformer("google/embeddinggemma-2", device="mps")
    states, labels = {}, {}
    for name, path in SOURCES.items():
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        states[name] = pooled_states(model, [JOINT.format(**row) for row in rows])
        labels[name] = np.array([row["label"] for row in rows])
        print(name, states[name][0].shape, flush=True)
    report = []
    for pooling, position in [("mean", 0), ("last", 1)]:
        for layer in range(states["train"][position].shape[1]):
            train = states["train"][position][:, layer]
            scaler = StandardScaler().fit(train)
            fitted = LogisticRegression(C=0.03, max_iter=3000, class_weight="balanced").fit(scaler.transform(train), labels["train"])
            entry = {"pooling": pooling, "layer": layer}
            for name in ["val", "test", "kirimi"]:
                entry[name] = round(float(roc_auc_score(labels[name], fitted.decision_function(scaler.transform(states[name][position][:, layer])))), 3)
            report.append(entry)
            print(json.dumps(entry), flush=True)
    (out / "layers.json").write_text(json.dumps(report), encoding="utf-8")


if __name__ == "__main__":
    main()
