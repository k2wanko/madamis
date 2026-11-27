import json
import shutil
import sys
from pathlib import Path

import numpy as np
import torch
from sentence_transformers import SentenceTransformer
from sklearn.linear_model import LogisticRegression

from eg2 import SOURCES
from eg2_tune import PREFIX, STRUCTURED, Judge
from probe import best_f1_threshold

UNSURE_RATE = 0.01
TOKENIZER_FILES = ["tokenizer.json", "tokenizer_config.json", "chat_template.jinja"]


def calibrate(val_scores, labels):
    threshold = float(best_f1_threshold(val_scores, labels))
    review_threshold = min(threshold, float(np.quantile(val_scores[~labels], max(0.0, 1 - UNSURE_RATE - float((val_scores[~labels] >= threshold).mean())))))
    calibration = LogisticRegression(C=1e6, max_iter=1000).fit(val_scores.reshape(-1, 1), labels)
    return {"threshold": threshold, "review_threshold": review_threshold, "scale": float(calibration.coef_[0][0]), "offset": float(calibration.intercept_[0])}


def main():
    run, out = Path(sys.argv[1]), Path(sys.argv[2])
    checkpoint = Path(sys.argv[3]) if len(sys.argv) > 3 else run / "best.pt"
    checkpoint_scores = checkpoint.with_name(checkpoint.stem + "-val-scores.npy")
    embedder = SentenceTransformer("google/embeddinggemma-2", device="cpu")
    embedder.float()
    judge = Judge(embedder)
    tuned = {name: value.float() for name, value in torch.load(checkpoint).items()}
    result = judge.load_state_dict(tuned, strict=False)
    print("loaded", len(tuned), "unexpected", len(result.unexpected_keys))
    model_dir = out / "hf"
    embedder[0].model.save_pretrained(model_dir)
    for name in TOKENIZER_FILES:
        found = list(Path.home().glob(f".cache/huggingface/hub/models--google--embeddinggemma-2/snapshots/*/{name}"))
        if found:
            (model_dir / name).unlink(missing_ok=True)
            shutil.copy(found[0], model_dir / name)
    run_labels = run / "val-labels.npy"
    labels = np.load(run_labels) if run_labels.exists() else np.array([json.loads(line)["label"] for line in SOURCES["val"].read_text(encoding="utf-8").splitlines()])
    val_scores = np.load(checkpoint_scores if checkpoint_scores.exists() else run / "val-scores.npy")
    probe = {"model": "embeddinggemma-2-judge", "template": PREFIX + STRUCTURED, "weights": judge.head.weight[0].tolist(), "bias": float(judge.head.bias[0]), **calibrate(val_scores, labels)}
    threshold, review_threshold = probe["threshold"], probe["review_threshold"]
    (out / "probe.json").write_text(json.dumps(probe, ensure_ascii=False), encoding="utf-8")
    print("threshold", threshold, "review", review_threshold, "scale", probe["scale"], "offset", probe["offset"], sorted(path.name for path in model_dir.iterdir()))


if __name__ == "__main__":
    main()
