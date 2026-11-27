import json
import sys
from pathlib import Path

import numpy as np
import torch
from transformers import AutoModelForCausalLM, AutoTokenizer

ROOT = Path(__file__).resolve().parent
DATA = ROOT.parent / "data"
MODEL = "google/gemma-4-E2B-it"
PLAIN = """登場人物: {cast}
次の文は {owner} に向けて書かれています。文中の「あなた」は {owner} を指します。

文: {sentence}

この文を読むと、次のことが分かりますか。
「{secret}」

「はい」か「いいえ」だけで答えてください。"""
BATCH = 16


def main():
    out = Path(sys.argv[1])
    files = [Path(name) for name in sys.argv[2:]] or [DATA / f"{split}.jsonl" for split in ["train", "val", "test"]]
    out.mkdir(parents=True, exist_ok=True)
    tokenizer = AutoTokenizer.from_pretrained(MODEL)
    tokenizer.padding_side = "left"
    model = AutoModelForCausalLM.from_pretrained(MODEL, dtype=torch.bfloat16).to("mps").eval()
    yes_ids = [i for token, i in tokenizer.get_vocab().items() if token.strip("▁ ") and "はい".startswith(token.strip("▁ "))]
    no_ids = [i for token, i in tokenizer.get_vocab().items() if token.strip("▁ ") and "いいえ".startswith(token.strip("▁ "))]
    for path in files:
        split = path.stem
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        texts = [
            tokenizer.apply_chat_template(
                [{"role": "user", "content": PLAIN.format(**{key: row[key] for key in ["cast", "owner", "secret", "sentence"]})}],
                tokenize=False,
                add_generation_prompt=True,
                enable_thinking=False,
            )
            for row in rows
        ]
        states = []
        probabilities = []
        for start in range(0, len(texts), BATCH):
            batch = tokenizer(texts[start : start + BATCH], return_tensors="pt", padding=True, add_special_tokens=False).to("mps")
            with torch.no_grad():
                result = model(**batch, output_hidden_states=True)
            states.append(torch.stack([layer[:, -1, :] for layer in result.hidden_states], dim=1).float().cpu().numpy().astype(np.float16))
            distribution = torch.softmax(result.logits[:, -1, :].float(), dim=-1)
            yes = distribution[:, yes_ids].sum(dim=-1)
            no = distribution[:, no_ids].sum(dim=-1)
            probabilities.append((yes / (yes + no)).cpu().numpy())
            print(f"{split} {start + len(batch['input_ids'])}/{len(texts)}", flush=True)
        np.save(out / f"{split}-states.npy", np.concatenate(states))
        np.save(out / f"{split}-p.npy", np.concatenate(probabilities))
        np.save(out / f"{split}-labels.npy", np.array([row["label"] for row in rows]))


main()
