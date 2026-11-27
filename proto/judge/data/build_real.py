import argparse
import hashlib
import json
import random
import sqlite3
from collections import Counter
from pathlib import Path

import numpy as np

DATA = Path(__file__).resolve().parent
REAL = DATA / "real"
DUMPS = DATA / "gate" / "dumps"
LABELING = DATA / "labeling"
VAL_REAL = ["雪見酒の宿", "星降る天文台の沈黙", "神楽の夜、十の面"]
AUTHOR = "real"
PREFIX = "task: classification | query: "
STRUCTURED = "読み手: {owner}\n登場人物:\n{cast}\n秘密: {secret}\n文: {sentence}"
DROPPED_VERDICTS = {"leak", "unsure"}


def model_text(owner, cast, secret, sentence):
    return PREFIX + STRUCTURED.format(owner=owner, cast=cast, secret=secret, sentence=sentence)


def make_row(work, kind, owner, cast, secret_index, secret, sentence, label):
    return {
        "scenario": work,
        "author": AUTHOR,
        "cast_text": cast,
        "cast_list": [],
        "owner": owner,
        "secret_id": f"r{secret_index}",
        "secret": secret,
        "sentence": sentence,
        "label": label,
        "kind": kind,
        "group": f"{work}:r{secret_index}:{owner}",
    }


def mined_drops():
    keys_path, labels_path = LABELING / "mined-real.keys.json", LABELING / "mined-real.labels.json"
    if not labels_path.exists():
        return set(), 0
    keys = json.loads(keys_path.read_text(encoding="utf-8"))
    labels = json.loads(labels_path.read_text(encoding="utf-8"))["questions"]
    dropped = {(key["scenario"], key["doc"], key["sentence_index"], key["secret_index"]) for qid, key in keys.items() if labels.get(qid) in DROPPED_VERDICTS}
    return dropped, len(labels)


def known_tells():
    keys_path, labels_path = LABELING / "known-real.keys.json", LABELING / "known-real.labels.json"
    if not labels_path.exists():
        return set()
    keys = json.loads(keys_path.read_text(encoding="utf-8"))
    labels = json.loads(labels_path.read_text(encoding="utf-8"))
    return {(keys[tell["doc"]]["work"], keys[tell["doc"]]["doc_index"], tell["n"], tell["secret"]) for tell in labels["tells"]}


class Scorer:
    def __init__(self, probe, cache):
        self.probe = json.loads(probe.read_text(encoding="utf-8")) if probe else None
        self.db = sqlite3.connect(str(cache)) if cache else None

    def score(self, row):
        if self.db is None:
            return None
        text = model_text(row["owner"], row["cast_text"], row["secret"], row["sentence"])
        found = self.db.execute("select v from e where k = ?", (hashlib.sha1(text.encode("utf-8")).hexdigest(),)).fetchone()
        return None if found is None else float(np.frombuffer(found[0], dtype=np.float32) @ np.array(self.probe["weights"]) + self.probe["bias"])


def work_rows(path, dropped, scorer, rng, hard_top, keep_rate, labeled_tells=frozenset()):
    work = path.stem
    dump = json.loads(path.read_text(encoding="utf-8"))
    secrets = dump["secrets"]
    documents = [doc for doc in dump["documents"] if doc["reader"]]
    casts = {doc["reader"]: doc["cast"] for doc in documents}
    rows = []
    negatives = []
    for doc_index, doc in enumerate(dump["documents"]):
        if not doc["reader"]:
            continue
        reader = doc["reader"]
        tells = {(mark["sentence"], mark["secret"]) for mark in doc["marks"] if mark["kind"] == "tells"}
        for sentence_index, sentence in enumerate(doc["sentences"]):
            for secret_index, secret in enumerate(secrets):
                knows = reader in secret["knowers"]
                if knows and ((sentence["text"], secret_index) in tells or (work, doc_index, sentence_index, secret_index) in labeled_tells):
                    rows.append(make_row(work, "real_tell", reader, doc["cast"], secret_index, secret["text"], sentence["text"], True))
                elif not knows and (work, doc_index, sentence_index, secret_index) not in dropped:
                    negatives.append(make_row(work, "real_nonknower", reader, doc["cast"], secret_index, secret["text"], sentence["text"], False))
    for secret_index, secret in enumerate(secrets):
        for reader in sorted(casts):
            if reader not in secret["knowers"]:
                rows.append(make_row(work, "real_verbatim", reader, casts[reader], secret_index, secret["text"], secret["text"] + "。", True))
    labeled_path = REAL / f"{work}.labeled.json"
    if labeled_path.exists():
        labeled = json.loads(labeled_path.read_text(encoding="utf-8"))
        for case in labeled["cases"]:
            secret = secrets[case["secret"]]
            for group, kind, label in [("leaks", "real_leak", True), ("safes", "real_safe", False)]:
                for item in case[group]:
                    rows.append(make_row(work, kind, item["reader"], casts[item["reader"]], case["secret"], secret["text"], item["sentence"], label))
    for row in negatives:
        row["score"] = scorer.score(row)
    ranked = sorted(negatives, key=lambda row: -(row["score"] if row["score"] is not None else -1e9))
    hard = ranked[:hard_top] if scorer.db is not None else []
    rest = ranked[len(hard):]
    kept = hard + [row for row in rest if rng.random() < keep_rate]
    for row in kept:
        row.pop("score", None)
    return rows + kept, len(negatives)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dumps", type=Path, default=DUMPS)
    parser.add_argument("--probe", type=Path)
    parser.add_argument("--cache", type=Path)
    parser.add_argument("--hard-top", type=int, default=300)
    parser.add_argument("--keep-rate", type=float, default=0.15)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--out", type=Path, default=REAL)
    args = parser.parse_args()

    rng = random.Random(args.seed)
    dropped, labeled_count = mined_drops()
    labeled_tells = known_tells()
    scorer = Scorer(args.probe, args.cache)
    splits = {"train": [], "val": []}
    report = {}
    for path in sorted(args.dumps.glob("*.json")):
        rows, available = work_rows(path, dropped, scorer, rng, args.hard_top, args.keep_rate, labeled_tells)
        split = "val" if path.stem in VAL_REAL else "train"
        for row in rows:
            row["id"] = f"{path.stem}:{len(splits[split])}"
            splits[split].append(row)
        report[path.stem] = {"split": split, "nonknower_available": available, **Counter(row["kind"] for row in rows)}
    missing = set(VAL_REAL) - {name for name, entry in report.items() if entry["split"] == "val"}
    if missing:
        raise SystemExit(f"validation works missing from dumps: {sorted(missing)}")
    args.out.mkdir(parents=True, exist_ok=True)
    for split, rows in splits.items():
        (args.out / f"{split}.jsonl").write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), encoding="utf-8")
        counts = Counter(row["kind"] for row in rows)
        print(f"{split}: works={len({row['scenario'] for row in rows})} rows={len(rows)} positive={sum(row['label'] for row in rows)} negative={sum(not row['label'] for row in rows)} kinds={dict(sorted(counts.items()))}")
    print(f"mined labels read={labeled_count} dropped pairs={len(dropped)} known-real tells={len(labeled_tells)}")
    for name, entry in report.items():
        print(name, json.dumps(entry, ensure_ascii=False))


if __name__ == "__main__":
    main()
