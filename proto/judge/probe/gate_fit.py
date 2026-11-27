import argparse
import hashlib
import json
import sqlite3
import sys
import time
import urllib.request
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.preprocessing import StandardScaler

from gate_lex import ScenarioFeatures
from notes import cast_of, confirmations

JUDGE = Path(__file__).resolve().parent.parent
OLD_SPLITS = {
    "val": JUDGE / "data" / "val.jsonl",
    "test": JUDGE / "data" / "test.jsonl",
    "swapped": JUDGE / "probe" / "controls" / "swapped.jsonl",
    "kirimi": JUDGE / "probe" / "controls" / "kirimi.jsonl",
}
HEAD_C = 0.01
STACK_C = 0.3
EASY_KEEP = 0.25
HARD_WEIGHT = 3.0
THRESHOLD_MARGIN = 0.1
REVIEW_FALSE_WARNINGS = 5
BUDGETS = [0, 2, 4, 6, 10, 15, 25]


class Embedder:
    def __init__(self, cache, url, workers=8):
        self.url = url.rstrip("/")
        self.workers = workers
        self.db = sqlite3.connect(str(cache), check_same_thread=False)
        self.db.execute("create table if not exists e (k text primary key, v blob)")
        self.db.commit()

    def fetch(self, text):
        body = json.dumps({"content": text, "embd_normalize": -1}).encode()
        for attempt in range(5):
            try:
                request = urllib.request.Request(self.url + "/embedding", data=body, headers={"Content-Type": "application/json"})
                with urllib.request.urlopen(request, timeout=300) as response:
                    return np.array(json.load(response)[0]["embedding"][0], dtype=np.float32)
            except Exception:
                if attempt == 4:
                    raise
                time.sleep(1 + attempt)

    def get(self, texts, label):
        keys = [hashlib.sha1(text.encode("utf-8")).hexdigest() for text in texts]
        unique = dict(zip(keys, texts))
        found = {}
        items = list(unique)
        for start in range(0, len(items), 500):
            chunk = items[start : start + 500]
            marks = ",".join("?" * len(chunk))
            for key, blob in self.db.execute(f"select k, v from e where k in ({marks})", chunk):
                found[key] = np.frombuffer(blob, dtype=np.float32)
        missing = [key for key in items if key not in found]
        started = time.time()
        with ThreadPoolExecutor(self.workers) as pool:
            for start in range(0, len(missing), 400):
                chunk = missing[start : start + 400]
                vectors = list(pool.map(lambda key: self.fetch(unique[key]), chunk))
                self.db.executemany("insert or replace into e values (?, ?)", [(key, vector.tobytes()) for key, vector in zip(chunk, vectors)])
                self.db.commit()
                found.update(zip(chunk, vectors))
                print(f"embed {label}: {start + len(chunk)}/{len(missing)} ({(start + len(chunk)) / (time.time() - started):.0f}/s)", file=sys.stderr, flush=True)
        return np.stack([found[key] for key in keys]).astype(np.float64)


def render(template, owner, cast, secret, sentence, note=None):
    note_text = f"\n注記: {note}" if note else ""
    return template.replace("{cast}", cast).replace("{owner}", owner).replace("{sentence}", sentence).replace("{secret}", secret).replace("{note}", note_text)


def build_pairs(dumps):
    rows = []
    casts = {}
    secrets = {}
    for path in sorted(dumps.glob("*.json")):
        dump = json.loads(path.read_text(encoding="utf-8"))
        scenario = path.stem
        secrets[scenario] = dump["secrets"]
        casts[scenario] = {doc["reader"]: doc["cast"] for doc in dump["documents"] if doc["reader"]}
        for doc_index, doc in enumerate(dump["documents"]):
            marks = defaultdict(list)
            for mark in doc["marks"]:
                marks[(mark["sentence"], mark["secret"])].append(mark["kind"])
            for sentence_index, sentence in enumerate(doc["sentences"]):
                for secret_index, secret in enumerate(dump["secrets"]):
                    know = [reader in secret["knowers"] for reader in doc["readers"]]
                    kinds = marks.get((sentence["text"], secret_index), [])
                    rows.append({
                        "scenario": scenario,
                        "doc": doc_index,
                        "reader": doc["reader"],
                        "readers": doc["readers"],
                        "sentence_index": sentence_index,
                        "sentence": sentence["text"],
                        "secret_index": secret_index,
                        "secret": secret["text"],
                        "knowers": secret["knowers"],
                        "everyone_knows": all(know),
                        "mark": "tells" if "tells" in kinds else ("denies" if "denies" in kinds else None),
                        "cast": doc["cast"],
                    })
    return rows, casts, secrets


def build_leak_rows(leaks_file, casts, secrets):
    spec = json.loads(leaks_file.read_text(encoding="utf-8"))
    rows = []
    for scenario, entries in spec.items():
        for entry in entries:
            for kind, sentence in [("verbatim", entry["secret"] + "。"), ("paraphrase", entry["paraphrase"])]:
                for secret_index, secret in enumerate(secrets[scenario]):
                    rows.append({
                        "scenario": scenario,
                        "reader": entry["reader"],
                        "sentence": sentence,
                        "kind": kind,
                        "secret_index": secret_index,
                        "secret": secret["text"],
                        "is_target": secret["text"] == entry["secret"],
                        "cast": casts[scenario][entry["reader"]],
                    })
    return rows


def old_cast_text(row):
    lines = []
    for person in cast_of(row):
        parts = []
        if person["role"]:
            parts.append(person["role"])
        if person["aliases"]:
            parts.append("別名: " + "、".join(person["aliases"]))
        lines.append(f"- {person['name']}: " + "。".join(parts) if parts else f"- {person['name']}")
    return "\n".join(lines)


def load_old():
    rows = []
    for split, path in OLD_SPLITS.items():
        for line in path.read_text(encoding="utf-8").splitlines():
            row = json.loads(line)
            row["split"] = split
            rows.append(row)
    for row in confirmations():
        row["split"] = "confirm"
        rows.append(row)
    return rows


def find_bags(rows):
    players = defaultdict(set)
    for row in rows:
        if row["reader"]:
            players[row["scenario"]].add(row["reader"])
    bags = defaultdict(list)
    for index, row in enumerate(rows):
        if not row["everyone_knows"]:
            continue
        for knower in row["knowers"]:
            if knower in players[row["scenario"]] and (row["reader"] == knower or (not row["reader"] and knower in row["readers"])):
                bags[(row["scenario"], row["secret_index"], knower)].append(index)
    return bags


def standardized_fit(X, y, weights, C):
    scaler = StandardScaler().fit(X)
    model = LogisticRegression(C=C, max_iter=3000).fit(scaler.transform(X), y, sample_weight=weights)
    coef = model.coef_[0] / scaler.scale_
    return coef, float(model.intercept_[0] - (coef * scaler.mean_).sum())


def training_rows(in_scope, witness, hard, others, keep_easy):
    positive = in_scope & witness
    negative = in_scope & (others | hard) & ~witness & (hard | keep_easy)
    index = np.where(positive | negative)[0]
    weights = np.where(hard[index] | witness[index], HARD_WEIGHT, 1.0 / EASY_KEEP)
    return index, witness[index], weights


def report(name, oof_scores, leak_scores, context):
    nonknower, hard, witness, leak_target_verbatim, leak_target_paraphrase = context
    negatives = np.sort(oof_scores[nonknower])[::-1]
    auc = roc_auc_score(np.r_[np.zeros(hard.sum()), np.ones(witness.sum())], np.r_[oof_scores[hard], oof_scores[witness]])
    cells = []
    for budget in BUDGETS:
        threshold = negatives[budget] + (1e-9 if budget == 0 else 0.0)
        count = (lambda scores: int((scores > threshold).sum())) if budget == 0 else (lambda scores: int((scores >= threshold).sum()))
        cells.append(f"FP<={budget}: verbatim {count(leak_scores[leak_target_verbatim])}/{leak_target_verbatim.sum()} paraphrase {count(leak_scores[leak_target_paraphrase])}/{leak_target_paraphrase.sum()}")
    print(f"{name:18} AUROC(hard vs witness) {auc:.4f} | " + " | ".join(cells), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dumps", type=Path, default=JUDGE / "data" / "gate" / "dumps")
    parser.add_argument("--leaks", type=Path, default=JUDGE / "data" / "gate" / "leaks.json")
    parser.add_argument("--probe", type=Path, default=JUDGE / "models" / "eg2-judge.probe.json")
    parser.add_argument("--out", type=Path, default=JUDGE / "models" / "eg2-judge-gate.probe.json")
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--url", default="http://127.0.0.1:8086")
    parser.add_argument("--works", nargs="*", default=[])
    parser.add_argument("--oof-out", type=Path)
    args = parser.parse_args()

    base = json.loads(args.probe.read_text(encoding="utf-8"))
    template = base["template"]
    head0 = np.array(base["weights"], dtype=np.float64)
    embedder = Embedder(args.cache, args.url)

    rows, casts, secrets = build_pairs(args.dumps)
    leak_rows = build_leak_rows(args.leaks, casts, secrets)
    if args.works:
        rows = [row for row in rows if row["scenario"] in args.works]
        leak_rows = [row for row in leak_rows if row["scenario"] in args.works]
    old_rows = load_old()
    scenarios = sorted({row["scenario"] for row in rows})
    scen = np.array([scenarios.index(row["scenario"]) for row in rows])
    leak_scen = np.array([scenarios.index(row["scenario"]) for row in leak_rows])
    n = len(rows)

    states = embedder.get([render(template, r["reader"], r["cast"], r["secret"], r["sentence"]) for r in rows], "pairs")
    leak_states = embedder.get([render(template, r["reader"], r["cast"], r["secret"], r["sentence"]) for r in leak_rows], "leaks")
    old_states = embedder.get([render(template, r["owner"], old_cast_text(r), r["secret"], r["sentence"], r.get("note")) for r in old_rows], "old")
    old_label = np.array([bool(r["label"]) for r in old_rows])

    baseline = states @ head0 + base["bias"]
    nonknower = np.array([not r["everyone_knows"] for r in rows])
    hard = np.array([r["mark"] == "denies" for r in rows])
    witness = np.array([r["mark"] == "tells" for r in rows])
    for members in find_bags(rows).values():
        tells = [i for i in members if rows[i]["mark"] == "tells"]
        witness[tells[0] if tells else members[int(np.argmax(baseline[members]))]] = True
    print(f"pairs {n}  non-knower {nonknower.sum()}  confirmed-negative {hard.sum()}  witnesses {witness.sum()}  old rows {len(old_rows)}  leak pairs {len(leak_rows)}")

    by_scenario = defaultdict(list)
    for row in rows:
        by_scenario[row["scenario"]].append(row)
    features = {name: ScenarioFeatures(items) for name, items in by_scenario.items()}
    lexical = np.array([features[r["scenario"]].features(r) for r in rows])
    leak_lexical = np.array([features[r["scenario"]].features(r) for r in leak_rows])

    keep_easy = np.random.default_rng(0).random(n) < EASY_KEEP

    def fit_head(scope):
        index, y, weights = training_rows(np.isin(scen, scope), witness, hard, nonknower, keep_easy)
        return standardized_fit(np.concatenate([states[index], old_states]), np.concatenate([y, old_label]), np.concatenate([weights, np.ones(len(old_label))]), HEAD_C)

    head_oof = np.zeros(n)
    head_leak_oof = np.zeros(len(leak_rows))
    for i in range(len(scenarios)):
        coef, bias = fit_head([j for j in range(len(scenarios)) if j != i])
        head_oof[scen == i] = states[scen == i] @ coef + bias
        head_leak_oof[leak_scen == i] = leak_states[leak_scen == i] @ coef + bias
    head_coef, head_bias = fit_head(list(range(len(scenarios))))
    head_final = states @ head_coef + head_bias
    head_leak_final = leak_states @ head_coef + head_bias

    def stack_inputs(head, lex):
        return np.stack([head, lex[:, 0], lex[:, 1]], axis=1)

    X = stack_inputs(head_oof, lexical)
    XL = stack_inputs(head_leak_oof, leak_lexical)
    context = (
        nonknower,
        hard,
        witness,
        np.array([r["is_target"] and r["kind"] == "verbatim" for r in leak_rows]),
        np.array([r["is_target"] and r["kind"] == "paraphrase" for r in leak_rows]),
    )
    print("score tables use the ordered non-knower scores of the leave-one-scenario-out run as thresholds")
    report("baseline head", baseline, leak_states @ head0 + base["bias"], context)
    report("refit head", head_oof, head_leak_oof, context)

    stack_oof = np.zeros(n)
    stack_leak_oof = np.zeros(len(leak_rows))
    for i in range(len(scenarios)):
        index, y, weights = training_rows(scen != i, witness, hard, nonknower, keep_easy)
        coef, bias = standardized_fit(X[index], y, weights, STACK_C)
        stack_oof[scen == i] = X[scen == i] @ coef + bias
        stack_leak_oof[leak_scen == i] = XL[leak_scen == i] @ coef + bias
    report("head+cov+hedge", stack_oof, stack_leak_oof, context)

    index, y, weights = training_rows(np.ones(n, dtype=bool), witness, hard, nonknower, keep_easy)
    (a, b, c), c0 = standardized_fit(X[index], y, weights, STACK_C)
    z_oof = X @ np.array([a, b, c]) + c0
    z_final = a * head_final + b * lexical[:, 0] + c * lexical[:, 1] + c0
    zl_final = a * head_leak_final + b * leak_lexical[:, 0] + c * leak_lexical[:, 1] + c0
    zl_oof = XL @ np.array([a, b, c]) + c0
    threshold = float(z_final[nonknower].max()) + THRESHOLD_MARGIN
    review_threshold = float(np.sort(z_oof[nonknower])[::-1][REVIEW_FALSE_WARNINGS - 1])
    print(f"stack coefficients head {a:.4f} coverage {b:.4f} hedge {c:.4f} bias {c0:.4f}")
    print(f"threshold {threshold:.4f} (largest non-knower score of the final model {z_final[nonknower].max():.4f} + {THRESHOLD_MARGIN}); review_threshold {review_threshold:.4f} ({REVIEW_FALSE_WARNINGS} held-out non-knower pairs at or above it)")
    verbatim, paraphrase = context[3], context[4]
    for label, level in [("threshold", threshold), ("review_threshold", review_threshold)]:
        print(
            f"at {label}: non-knower pairs flagged: held-out {int((z_oof[nonknower] >= level).sum())}, final model {int((z_final[nonknower] >= level).sum())}"
            f" | verbatim leaks: held-out {int((zl_oof[verbatim] >= level).sum())}/{verbatim.sum()}, final {int((zl_final[verbatim] >= level).sum())}/{verbatim.sum()}"
            f" | paraphrase leaks: held-out {int((zl_oof[paraphrase] >= level).sum())}/{paraphrase.sum()}, final {int((zl_final[paraphrase] >= level).sum())}/{paraphrase.sum()}"
        )

    if args.oof_out:
        args.oof_out.write_text(json.dumps({
            "held_out_nonknower": [{"scenario": rows[i]["scenario"], "mark": rows[i]["mark"], "score": float(stack_oof[i])} for i in np.where(nonknower)[0]],
            "final_nonknower_max": float(z_final[nonknower].max()),
            "threshold": threshold,
        }, ensure_ascii=False), encoding="utf-8")

    probe = dict(base)
    probe["model"] = base["model"] + "-gate"
    gate = {
        "weights": (a * head_coef).tolist(),
        "bias": float(a * head_bias + c0),
        "coverage": float(b),
        "hedge": float(c),
        "threshold": threshold,
        "review_threshold": threshold,
    }
    probe["gate"] = gate
    args.out.write_text(json.dumps(probe, ensure_ascii=False), encoding="utf-8")
    print("wrote", args.out)
    review = dict(probe)
    review["gate"] = dict(gate, review_threshold=review_threshold)
    review_out = args.out.with_name(args.out.name.replace(".probe.json", "-review.probe.json"))
    review_out.write_text(json.dumps(review, ensure_ascii=False), encoding="utf-8")
    print("wrote", review_out)


if __name__ == "__main__":
    main()
