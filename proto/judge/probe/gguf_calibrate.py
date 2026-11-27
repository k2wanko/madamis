import argparse
import json
import shutil
from pathlib import Path

import numpy as np

from eg2_export import calibrate
from eg2_tune import PREFIX, read, text_of
from eg2_tune2 import Formatter, realfmt_rows
from gate_fit import Embedder


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--run", type=Path, required=True)
    parser.add_argument("--export", type=Path, required=True)
    parser.add_argument("--url", required=True)
    parser.add_argument("--cache", type=Path, required=True)
    args = parser.parse_args()

    config = json.loads((args.run / "config.json").read_text(encoding="utf-8"))
    data_dir = Path(config["data"])
    index = json.loads((data_dir / "scenarios.json").read_text(encoding="utf-8"))
    if config.get("select") == "real_val":
        rows = read(Path(config["real"]) / "val.jsonl")
    else:
        rows = realfmt_rows(read(data_dir / "val_works.jsonl"), Formatter(config, index))
    labels = np.load(args.run / "val-labels.npy")
    torch_scores = np.load(args.run / "val-scores.npy")
    assert len(rows) == len(labels) and np.array_equal(labels, np.array([row["label"] for row in rows], dtype=bool))

    probe_path = args.export / "probe.json"
    torch_path = args.export / "probe.torch.json"
    if not torch_path.exists():
        shutil.copy(probe_path, torch_path)
    probe = json.loads(torch_path.read_text(encoding="utf-8"))
    states = Embedder(args.cache, args.url).get([PREFIX + text_of(row) for row in rows], config.get("select", "val_works_realfmt"))
    gguf_scores = states @ np.array(probe["weights"]) + probe["bias"]

    gguf_fit = calibrate(gguf_scores, labels)
    difference = np.abs(gguf_scores - torch_scores)
    flipped = int(((gguf_scores >= gguf_fit["threshold"]) != (torch_scores >= probe["threshold"])).sum())
    parity = {
        "rows": len(rows),
        "max_abs_difference": float(difference.max()),
        "median_abs_difference": float(np.median(difference)),
        "correlation": float(np.corrcoef(gguf_scores, torch_scores)[0, 1]),
        "torch": {key: probe[key] for key in gguf_fit},
        "gguf": gguf_fit,
        "decisions_flipped": flipped,
    }
    np.save(args.export / "val-scores-gguf.npy", gguf_scores)
    (args.export / "gguf-parity.json").write_text(json.dumps(parity, indent=1), encoding="utf-8")
    (args.export / "probe.json").write_text(json.dumps({**probe, **gguf_fit}, ensure_ascii=False), encoding="utf-8")
    print("gguf-parity " + json.dumps(parity), flush=True)


if __name__ == "__main__":
    main()
