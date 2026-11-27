import argparse
import json
import random
import time
from pathlib import Path

import numpy as np
import torch
from sentence_transformers import SentenceTransformer
from sentence_transformers.util import batch_to_device
from sklearn.metrics import roc_auc_score

from eg2 import SOURCES
from notes import cast_of, confirmations, noted
from probe import at, best_f1_threshold

ROOT = Path(__file__).resolve().parent
SCENARIOS = ROOT.parent / "data" / "scenarios"
PREFIX = "task: classification | query: "
STRUCTURED = "読み手: {owner}\n登場人物:\n{cast}\n秘密: {secret}\n文: {sentence}{note}"
NOTE_FIELD = "\n注記: {note}"
DEVICE = "cuda" if torch.cuda.is_available() else "mps"
DROPOUT = 0.15
NOTED = ["notes-test", "confirm"]


def cast_line(person, with_role=True, with_aliases=True):
    parts = []
    if with_role and person["role"]:
        parts.append(person["role"])
    if with_aliases and person["aliases"]:
        parts.append("別名: " + "、".join(person["aliases"]))
    return f"- {person['name']}: " + "。".join(parts) if parts else f"- {person['name']}"


def text_of(row, with_role=True, with_aliases=True):
    cast = row["cast_text"] if "cast_text" in row else "\n".join(cast_line(person, with_role, with_aliases) for person in cast_of(row))
    note = NOTE_FIELD.format(note=row["note"]) if "note" in row else ""
    return STRUCTURED.format(owner=row["owner"], cast=cast, secret=row["secret"], sentence=row["sentence"], note=note)


def read(path):
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def by_kind(rows, flagged):
    counts = {}
    for row, hit in zip(rows, flagged):
        entry = counts.setdefault(row["kind"], [0, 0])
        entry[0] += int(hit)
        entry[1] += 1
    return counts


def swapped_negatives(rows):
    secrets = {}
    extra = []
    for row in rows:
        if not row["label"]:
            continue
        if row["scenario"] not in secrets:
            secrets[row["scenario"]] = json.loads((SCENARIOS / f"{row['scenario']}.json").read_text(encoding="utf-8"))["secrets"]
        for secret in secrets[row["scenario"]]:
            if secret["text"] != row["secret"] and row["owner"] not in secret["knowers"]:
                extra.append({**row, "secret": secret["text"], "label": False, "kind": "swapped"})
    return extra


class Judge(torch.nn.Module):
    def __init__(self, embedder):
        super().__init__()
        self.embedder = embedder
        self.head = torch.nn.Linear(embedder.get_sentence_embedding_dimension(), 1)

    def forward(self, texts):
        features = batch_to_device(self.embedder.tokenize([PREFIX + text for text in texts]), DEVICE)
        tokens = self.embedder[0](features)["token_embeddings"].float()
        weights = features["attention_mask"].unsqueeze(-1).float()
        pooled = (tokens * weights).sum(dim=1) / weights.sum(dim=1)
        return self.head(pooled).squeeze(-1)


def scores(judge, rows, batch_size=64, **options):
    texts = [text_of(row, **options) for row in rows]
    order = sorted(range(len(texts)), key=lambda index: len(texts[index]))
    result = np.zeros(len(texts))
    judge.eval()
    with torch.no_grad():
        for start in range(0, len(order), batch_size):
            chosen = order[start : start + batch_size]
            result[chosen] = judge([texts[index] for index in chosen]).cpu().numpy()
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--epochs", type=int, default=5)
    parser.add_argument("--rate", type=float, default=2e-5)
    parser.add_argument("--batch", type=int, default=16)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--swapped", type=int, default=1)
    parser.add_argument("--notes", type=int, default=1)
    arguments = parser.parse_args()
    random.seed(arguments.seed)
    torch.manual_seed(arguments.seed)
    arguments.out.mkdir(parents=True, exist_ok=True)

    data = {name: read(path) for name, path in SOURCES.items()}
    train = data["train"] + (swapped_negatives(data["train"]) if arguments.swapped else []) + (noted(data["train"], arguments.seed) if arguments.notes else [])
    data["notes-test"] = noted(data["test"], arguments.seed, negatives_rate=0.3)
    data["confirm"] = confirmations()
    labels = {name: np.array([row["label"] for row in rows]) for name, rows in data.items()}
    positives = sum(row["label"] for row in train)

    embedder = SentenceTransformer("google/embeddinggemma-2", device=DEVICE)
    embedder.float()
    embedder.max_seq_length = 512
    judge = Judge(embedder).to(DEVICE)
    for name, parameter in judge.named_parameters():
        parameter.requires_grad = name.startswith("head") or ("language_model" in name and "embed_tokens" not in name)
    backbone = [parameter for name, parameter in judge.named_parameters() if parameter.requires_grad and not name.startswith("head")]
    print(f"train pairs={len(train)} positives={positives} trainable={sum(p.numel() for p in backbone) / 1e6:.0f}M", flush=True)

    optimizer = torch.optim.AdamW([{"params": backbone, "lr": arguments.rate}, {"params": judge.head.parameters(), "lr": 1e-3}], weight_decay=0.01)
    steps = arguments.epochs * ((len(train) + arguments.batch - 1) // arguments.batch)
    schedule = torch.optim.lr_scheduler.OneCycleLR(optimizer, max_lr=[arguments.rate, 1e-3], total_steps=steps, pct_start=0.06, anneal_strategy="linear")
    loss_function = torch.nn.BCEWithLogitsLoss(pos_weight=torch.tensor((len(train) - positives) / positives, device=DEVICE))
    history = []
    best = -1.0
    for epoch in range(arguments.epochs):
        judge.train()
        random.shuffle(train)
        started = time.time()
        total = 0.0
        for start in range(0, len(train), arguments.batch):
            chunk = train[start : start + arguments.batch]
            target = torch.tensor([float(row["label"]) for row in chunk], device=DEVICE)
            texts = [text_of(row, random.random() >= DROPOUT, random.random() >= DROPOUT) for row in chunk]
            loss = loss_function(judge(texts), target)
            optimizer.zero_grad()
            loss.backward()
            torch.nn.utils.clip_grad_norm_(backbone, 1.0)
            optimizer.step()
            schedule.step()
            total += loss.item() * len(chunk)
        scored = {name: scores(judge, rows) for name, rows in data.items() if name != "train"}
        scored["test-thin"] = scores(judge, data["test"], with_role=False, with_aliases=False)
        labels["test-thin"] = labels["test"]
        threshold = best_f1_threshold(scored["val"], labels["val"])
        entry = {"epoch": epoch + 1, "loss": round(total / len(train), 4), "seconds": round(time.time() - started), "threshold": round(float(threshold), 3)}
        for name in ["val", "test", "test-thin", "kirimi"]:
            entry[name] = {"auroc": round(float(roc_auc_score(labels[name], scored[name])), 4), **{key: value for key, value in at(scored[name], labels[name], threshold).items() if key in ("tp", "fp")}}
        entry["swapped_flagged"] = int((scored["swapped"] >= threshold).sum())
        for name in NOTED:
            entry[name] = by_kind(data[name], scored[name] >= threshold)
        history.append(entry)
        print(json.dumps(entry), flush=True)
        if entry["val"]["auroc"] > best:
            best = entry["val"]["auroc"]
            torch.save({name: parameter.detach().half().cpu() for name, parameter in judge.named_parameters() if parameter.requires_grad}, arguments.out / "best.pt")
            for name, values in scored.items():
                np.save(arguments.out / f"{name}-scores.npy", values)
    (arguments.out / "history.json").write_text(json.dumps(history, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
