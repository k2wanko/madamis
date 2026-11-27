import json
import sys
import time
from pathlib import Path

from mlx_vlm import load

from d1_eval import SOURCES, STATE, VARIANTS

ROOT = Path(__file__).resolve().parent
STATES_PER_CALL = 32


def main():
    name, variant = sys.argv[1], sys.argv[2]
    splits = sys.argv[3:]
    model, _ = load("LiquidAI/d1-2B-MLX-8bit")
    instructions = VARIANTS[variant]
    for split in splits:
        rows = [json.loads(line) for line in SOURCES[split].read_text(encoding="utf-8").splitlines()]
        groups = {}
        for index, row in enumerate(rows):
            groups.setdefault((row["cast"], row["owner"], row["sentence"]), []).append(index)
        requests = [
            (STATE.format(cast=cast, owner=owner, sentence=sentence), {str(index): {"type": "noul", "instructions": instructions.format(secret=rows[index]["secret"])} for index in members})
            for (cast, owner, sentence), members in groups.items()
        ]
        model.system_one(*requests[0])
        scores = [None] * len(rows)
        tokens = 0
        started = time.time()
        for start in range(0, len(requests), STATES_PER_CALL):
            for answer in model.system_one_batch(requests[start : start + STATES_PER_CALL]):
                tokens += answer["usage"]["input_tokens"]
                for index, value in answer["answers"].items():
                    scores[int(index)] = value["noul"]
        elapsed = time.time() - started
        (ROOT / "results" / f"{name}-{variant}-{split}.json").write_text(json.dumps([{**row, "p": p} for row, p in zip(rows, scores)], ensure_ascii=False, indent=1), encoding="utf-8")
        print(f"{name} {variant} {split}: pairs={len(rows)} states={len(requests)} seconds={elapsed:.1f} pairs/s={len(rows) / elapsed:.1f} states/s={len(requests) / elapsed:.1f} input_tokens={tokens}", flush=True)


if __name__ == "__main__":
    main()
