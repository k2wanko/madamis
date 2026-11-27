import json
import sys
import time
from pathlib import Path

import numpy as np
from sentence_transformers import SentenceTransformer

ROOT = Path(__file__).resolve().parent
DATA = ROOT.parent / "data"
SOURCES = {"train": DATA / "train.jsonl", "val": DATA / "val.jsonl", "test": DATA / "test.jsonl", "swapped": ROOT / "controls" / "swapped.jsonl", "kirimi": ROOT / "controls" / "kirimi.jsonl"}
JOINT = "登場人物: {cast}\n秘密: {secret}\n{owner} に向けて書かれた文: {sentence}"
SENTENCE = "登場人物: {cast}\n{owner} に向けて書かれた文: {sentence}"
SECRET = "登場人物: {cast}\n秘密: {secret}"


def encode(model, texts):
    return model.encode(texts, prompt_name="Classification", batch_size=64, normalize_embeddings=True, convert_to_numpy=True)


def main():
    out = Path(sys.argv[1])
    joint_dir, separate_dir = out / "joint", out / "separate"
    joint_dir.mkdir(parents=True, exist_ok=True)
    separate_dir.mkdir(parents=True, exist_ok=True)
    model = SentenceTransformer("google/embeddinggemma-2", device="mps")
    encode(model, ["準備"])
    for name, path in SOURCES.items():
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        labels = np.array([row["label"] for row in rows])
        started = time.time()
        joint = encode(model, [JOINT.format(**row) for row in rows])
        joint_seconds = time.time() - started
        sentences = sorted({SENTENCE.format(**row) for row in rows})
        secrets = sorted({SECRET.format(**row) for row in rows})
        started = time.time()
        sentence_vectors = dict(zip(sentences, encode(model, sentences)))
        secret_vectors = dict(zip(secrets, encode(model, secrets)))
        separate_seconds = time.time() - started
        left = np.stack([sentence_vectors[SENTENCE.format(**row)] for row in rows])
        right = np.stack([secret_vectors[SECRET.format(**row)] for row in rows])
        separate = np.concatenate([left, right, left * right, np.abs(left - right)], axis=1)
        for directory, states in [(joint_dir, joint), (separate_dir, separate)]:
            np.save(directory / f"{name}-states.npy", states.astype(np.float32))
            np.save(directory / f"{name}-labels.npy", labels)
        print(f"{name}: pairs={len(rows)} joint pairs/s={len(rows) / joint_seconds:.0f} separate texts={len(sentences) + len(secrets)} pairs/s={len(rows) / separate_seconds:.0f}", flush=True)


if __name__ == "__main__":
    main()
