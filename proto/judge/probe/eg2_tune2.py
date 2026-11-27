import argparse
import json
import math
import random
import re
import time
from collections import defaultdict
from pathlib import Path

import numpy as np
import torch
from sentence_transformers import SentenceTransformer
from sklearn.metrics import roc_auc_score

from augment import augment, real_format, reader_in_secret, swap_reader
from eg2_tune import DEVICE, DROPOUT, PREFIX, Judge, cast_line, text_of
from notes import noted
from probe import best_f1_threshold

ROOT = Path(__file__).resolve().parent
JUDGE = ROOT.parent
DATA = JUDGE / "data" / "v2"
NLI_RAW = JUDGE / "data" / "nli" / "raw"
INTRO_POOL = JUDGE / "data" / "intro_pool.txt"
NLI_FILES = {"jnli": "jnli-train.parquet", "jsnli": "jsnli-train.parquet"}
EVAL_SETS = ["val_works", "val_author"]
MINABLE = {"natural_negative", "hard_negative", "pair_safe"}
HEAD_RATE = 1e-3
WARMUP = 0.06


def read(path):
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]


def plain(row):
    return {key: value for key, value in row.items() if key != "pair"}


def swapped_negatives(rows, index):
    extra = []
    for row in rows:
        if not row["label"]:
            continue
        for secret in index[row["scenario"]]["secrets"]:
            if secret["text"] != row["secret"] and row["owner"] not in secret["knowers"]:
                extra.append({**plain(row), "id": None, "secret": secret["text"], "secret_id": secret["id"], "label": False, "kind": "swapped"})
    return extra


def load_nli(names):
    import pandas as pd

    rows = []
    for name in names:
        frame = pd.read_parquet(NLI_RAW / NLI_FILES[name])
        for premise, hypothesis, label in zip(frame["premise"], frame["hypothesis"], frame["label"]):
            if name == "jsnli":
                premise, hypothesis = "".join(premise.split()), "".join(hypothesis.split())
            rows.append({"id": None, "scenario": "nli", "author": "nli", "cast_list": [], "owner": "", "secret": hypothesis, "sentence": premise, "label": int(label) == 0, "kind": f"nli_{name}"})
    return rows


def load_mined(paths):
    weights = {}
    dropped = set()
    for path in paths:
        labels = json.loads(Path(path).read_text(encoding="utf-8"))["questions"]
        keys = json.loads(Path(str(path).replace(".labels.json", ".keys.json")).read_text(encoding="utf-8"))
        for question, verdict in labels.items():
            row_id = keys[question]["row"]
            if verdict == "leak":
                dropped.add(row_id)
            elif verdict == "safe":
                weights[row_id] = True
    return weights, dropped


def train_rows(config, index):
    base = read(Path(config["data"]) / "train.jsonl")
    confirmed, dropped = load_mined(config["mined"])
    base = [row for row in base if row["id"] not in dropped]
    for row in base:
        row["weight"] = config["mined_weight"] if row["id"] in confirmed else 1.0
    extra = []
    if config["swapped"]:
        extra += swapped_negatives(base, index)
    if config["notes"]:
        extra += [plain(row) for row in noted(base, config["seed"])]
    for row in extra:
        row["weight"] = 1.0
        row["id"] = None
    print(f"train base={len(base)} swapped/notes={len(extra)} mined_confirmed={len(confirmed)} mined_dropped={len(dropped)}", flush=True)
    return base + extra


def units_of(rows):
    grouped = defaultdict(list)
    singles = []
    for row in rows:
        if row.get("pair"):
            grouped[row["pair"]].append(row)
        else:
            singles.append([row])
    paired = []
    for members in grouped.values():
        if len(members) == 2:
            paired.append(sorted(members, key=lambda row: not row["label"]))
        else:
            singles += [[{**plain(row)}] for row in members]
    return paired + singles


class Formatter:
    def __init__(self, config, index):
        self.config = config
        self.index = index
        self.people = [(scenario, person) for scenario, entry in index.items() if entry["split"] == "train" for person in entry["cast"]]
        path = Path(config.get("intro_pool") or INTRO_POOL)
        self.intro_pool = [line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip()] if path.exists() else []
        self.options = {
            "secret_period": config.get("secret_period", 0.7),
            "secret_alias": config.get("secret_alias", 0.7),
            "intro_rate": config.get("intro_rate", 0.7),
            "extra_people": config.get("extra_people", 5),
        }

    def knowers(self, row):
        entry = self.index[row["scenario"]]
        return next((set(secret["knowers"]) for secret in entry["secrets"] if secret["id"] == row.get("secret_id") or secret["text"] == row["secret"]), set())

    def apply(self, unit, rng, rename):
        scenario = unit[0]["scenario"]
        if scenario not in self.index:
            return unit
        config = self.config
        unit = swap_reader(unit, self.knowers(unit[0]), rng, config.get("swap_negative", 0.3), config.get("swap_positive", 0.3))
        if rename and (config["aug_names"] or config["aug_places"] or config["aug_times"]):
            unit, _ = augment(unit, self.index[scenario]["places"], rng, config["aug_names"], config["aug_places"], config["aug_times"])
        others = [person for owner, person in self.people if owner != scenario]
        return real_format(unit, rng, others, self.intro_pool, self.options)


def epoch_units(units, nli, config, index, epoch, formatter):
    rng = random.Random(config["seed"] * 1000 + epoch)
    chosen = []
    for position, unit in enumerate(units):
        unit_rng = random.Random(f"{config['seed']}:{epoch}:{position}")
        unit = formatter.apply(unit, unit_rng, True)
        unit = [{**row, "with_role": unit_rng.random() >= DROPOUT, "with_aliases": unit_rng.random() >= DROPOUT} for row in unit]
        chosen.append(unit)
    if nli and config["nli_ratio"] > 0:
        count = min(len(nli), int(round(config["nli_ratio"] * sum(len(unit) for unit in units))))
        chosen += [[{**row, "weight": config["nli_weight"]}] for row in rng.sample(nli, count)]
    rng.shuffle(chosen)
    batches = []
    current = []
    for unit in chosen:
        if current and len(current) + len(unit) > config["batch"]:
            batches.append(current)
            current = []
        current = current + unit
    if current:
        batches.append(current)
    return batches, rng


def planned_steps(units, config):
    rows = sum(len(unit) for unit in units)
    rows += int(round(config["nli_ratio"] * rows)) if config["nli"] else 0
    per_epoch = math.ceil(rows / config["batch"]) + 1
    if config["limit_steps"]:
        per_epoch = min(per_epoch, config["limit_steps"])
    return per_epoch


def realfmt_rows(rows, formatter):
    out = []
    for position, unit in enumerate(units_of(rows)):
        out += formatter.apply(unit, random.Random(f"eval:{position}"), False)
    return out


def reader_secret_stats(rows):
    inside = [row for row in rows if row["cast_list"] and reader_in_secret(row)]
    positives = sum(row["label"] for row in inside)
    total_positive = sum(row["label"] for row in rows if row["cast_list"])
    total = sum(1 for row in rows if row["cast_list"])
    return {"reader_in_secret_rows": len(inside), "reader_in_secret_positive": positives, "reader_in_secret_negative": len(inside) - positives, "reader_in_secret_positive_rate": round(positives / max(1, len(inside)), 4), "overall_positive_rate": round(total_positive / max(1, total), 4), "swapped_reader_rows": sum(bool(row.get("swapped_reader")) for row in rows)}


def tuned_name(name):
    return name.startswith("head") or ("language_model" in name and "embed_tokens" not in name)


def layer_of(name):
    found = re.search(r"\.layers\.(\d+)\.", name)
    return int(found.group(1)) if found else None


def make_judge(trainable_from=None, max_length=768, freeze_below=0):
    embedder = SentenceTransformer("google/embeddinggemma-2", device=DEVICE)
    embedder.float()
    embedder.max_seq_length = max_length
    judge = Judge(embedder).to(DEVICE)
    frozen = 0
    for name, parameter in judge.named_parameters():
        below = freeze_below and layer_of(name) is not None and layer_of(name) < freeze_below
        frozen += bool(below and tuned_name(name))
        parameter.requires_grad = tuned_name(name) and not below
    if freeze_below and not frozen:
        raise SystemExit(f"--freeze-below {freeze_below} matched no layer parameters")
    if trainable_from is not None:
        loaded = torch.load(trainable_from, map_location="cpu")
        judge.load_state_dict({name: value.float() for name, value in loaded.items()}, strict=False)
    return judge


def scores(judge, rows, batch_size=64):
    texts = [text_of(row) for row in rows]
    order = sorted(range(len(texts)), key=lambda index: len(texts[index]))
    result = np.zeros(len(texts))
    judge.eval()
    with torch.no_grad():
        for start in range(0, len(order), batch_size):
            chosen = order[start : start + batch_size]
            result[chosen] = judge([texts[index] for index in chosen]).cpu().numpy()
    return result


def auroc(labels, values):
    labels = np.asarray(labels, dtype=bool)
    if labels.all() or not labels.any():
        return None
    return round(float(roc_auc_score(labels, values)), 4)


def summary(rows, values, threshold):
    labels = np.array([row["label"] for row in rows], dtype=bool)
    correct = (values >= threshold) == labels
    kinds = defaultdict(list)
    authors = defaultdict(list)
    for position, row in enumerate(rows):
        kinds[row["kind"]].append(position)
        authors[row["author"]].append(position)
    pairs = defaultdict(dict)
    for position, row in enumerate(rows):
        if row.get("pair"):
            pairs[row["pair"]][row["label"]] = values[position]
    ordered = [members[True] > members[False] for members in pairs.values() if len(members) == 2]
    return {
        "rows": len(rows),
        "auroc": auroc(labels, values),
        "accuracy": round(float(correct.mean()), 4),
        "kinds": {kind: {"n": len(found), "accuracy": round(float(correct[found].mean()), 4)} for kind, found in sorted(kinds.items())},
        "authors": {author: {"n": len(found), "auroc": auroc(labels[found], values[found]), "accuracy": round(float(correct[found].mean()), 4)} for author, found in sorted(authors.items())},
        "pair_leak_above_safe": round(float(np.mean(ordered)), 4) if ordered else None,
        "pairs": len(ordered),
    }


def schedule_factor(total):
    warm = max(1, int(total * WARMUP))

    def factor(step):
        if step < warm:
            return (step + 1) / warm
        return max(0.0, (total - step) / max(1, total - warm))

    return factor


def save_atomic(value, path):
    temporary = path.with_name(path.name + ".tmp")
    torch.save(value, temporary)
    temporary.replace(path)


def train(args):
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    config_path = out / "config.json"
    last = out / "last.pt"
    if last.exists() and not args.fresh:
        config = json.loads(config_path.read_text(encoding="utf-8"))
        print(f"resuming from {last}", flush=True)
    else:
        config = {key: (str(value) if isinstance(value, Path) else value) for key, value in vars(args).items() if key not in ("command", "out", "fresh", "handler")}
        config["mined"] = [str(path) for path in args.mined]
        config_path.write_text(json.dumps(config, ensure_ascii=False, indent=1), encoding="utf-8")
    random.seed(config["seed"])
    torch.manual_seed(config["seed"])
    data_dir = Path(config["data"])
    index = json.loads((data_dir / "scenarios.json").read_text(encoding="utf-8"))
    rows = train_rows(config, index)
    cycled = []
    chunk = 0
    if config.get("real"):
        real = read(Path(config["real"]) / "train.jsonl")
        if config.get("cycle_nonknower"):
            cycled = [row for row in real if row["kind"] == "real_nonknower"]
            real = [row for row in real if row["kind"] != "real_nonknower"]
            random.Random(config["seed"]).shuffle(cycled)
        chunk = math.ceil(len(cycled) / config["epochs"])
        mixed = random.Random(config["seed"]).sample(rows, min(len(rows), int(round(config["json_ratio"] * (len(real) + chunk)))))
        print(f"real rows={len(real)} cycled nonknower rows={len(cycled)} per epoch={chunk} json rows mixed={len(mixed)}", flush=True)
        rows = real + mixed
    base_units = units_of(rows)

    def units_for(epoch):
        return base_units + [[row] for row in cycled[epoch * chunk : (epoch + 1) * chunk]]

    units = units_for(0)
    rows = [row for unit in units for row in unit]
    nli = load_nli(config["nli"]) if config["nli"] else []
    formatter = Formatter(config, index)
    evals = {name: read(data_dir / f"{name}.jsonl") for name in EVAL_SETS}
    evals = {**evals, **{f"{name}_realfmt": realfmt_rows(members, formatter) for name, members in evals.items() if members}}
    if config.get("real"):
        evals["real_val"] = read(Path(config["real"]) / "val.jsonl")
    select = config.get("select", "val_works_realfmt")
    positives = sum(row["label"] for row in rows)
    judge = make_judge(config.get("init"), max_length=config.get("max_length", 768), freeze_below=config.get("freeze_below", 0))
    backbone = [parameter for name, parameter in judge.named_parameters() if parameter.requires_grad and not name.startswith("head")]
    trainable = {name: parameter for name, parameter in judge.named_parameters() if tuned_name(name)}
    per_epoch = planned_steps(units, config)
    total = per_epoch * config["epochs"]
    print(f"rows={len(rows)} units={len(units)} pairs={sum(len(unit) == 2 for unit in units)} positives={positives} nli={len(nli)} steps/epoch~{per_epoch} total~{total} trainable={sum(p.numel() for p in backbone) / 1e6:.0f}M", flush=True)
    optimizer = torch.optim.AdamW([{"params": backbone, "lr": config["rate"]}, {"params": judge.head.parameters(), "lr": config.get("head_rate", HEAD_RATE)}], weight_decay=0.01)
    schedule = torch.optim.lr_scheduler.LambdaLR(optimizer, schedule_factor(total))
    start_epoch = 0
    history = []
    best = -1.0
    if last.exists() and not args.fresh:
        state = torch.load(last, map_location="cpu", weights_only=False)
        judge.load_state_dict({name: value.float() for name, value in state["trainable"].items()}, strict=False)
        optimizer.load_state_dict(state["optimizer"])
        schedule.load_state_dict(state["schedule"])
        start_epoch, history, best = state["epoch"], state["history"], state["best"]
        print(f"resumed at epoch {start_epoch} step {schedule.last_epoch}", flush=True)
    bce = torch.nn.BCEWithLogitsLoss(reduction="none", pos_weight=torch.tensor((len(rows) - positives) / positives, device=DEVICE))
    for epoch in range(start_epoch, config["epochs"]):
        batches, rng = epoch_units(units_for(epoch), nli, config, index, epoch, formatter)
        if config["limit_steps"]:
            batches = batches[: config["limit_steps"]]
        print("reader-secret " + json.dumps(reader_secret_stats([row for batch in batches for row in batch])), flush=True)
        judge.train()
        started = time.time()
        totals = defaultdict(float)
        seen = 0
        for step, batch in enumerate(batches):
            texts = [text_of(row, row.get("with_role", True), row.get("with_aliases", True)) for row in batch]
            target = torch.tensor([float(row["label"]) for row in batch], device=DEVICE)
            weight = torch.tensor([row.get("weight", 1.0) for row in batch], device=DEVICE)
            logits = judge(texts)
            classification = (bce(logits, target) * weight).sum() / weight.sum()
            leaks = [position for position, row in enumerate(batch) if row.get("pair") and row["label"]]
            safes = [next(other for other, candidate in enumerate(batch) if candidate.get("pair") == batch[position]["pair"] and not candidate["label"]) for position in leaks]
            ranking = torch.relu(config["margin"] - (logits[leaks] - logits[safes])).mean() if leaks else torch.zeros((), device=DEVICE)
            loss = classification + config["rank_weight"] * ranking
            optimizer.zero_grad()
            loss.backward()
            torch.nn.utils.clip_grad_norm_(backbone, 1.0)
            optimizer.step()
            if schedule.last_epoch < total:
                schedule.step()
            seen += len(batch)
            totals["loss"] += loss.item() * len(batch)
            totals["bce"] += classification.item() * len(batch)
            totals["rank"] += ranking.item() * len(batch)
            if (step + 1) % config["log_every"] == 0 or step + 1 == len(batches):
                elapsed = time.time() - started
                eta = elapsed / (step + 1) * (len(batches) - step - 1)
                print(f"epoch {epoch + 1}/{config['epochs']} step {step + 1}/{len(batches)} loss {totals['loss'] / seen:.4f} bce {totals['bce'] / seen:.4f} rank {totals['rank'] / seen:.4f} rows/s {seen / elapsed:.1f} elapsed {elapsed / 60:.1f}m eta {eta / 60:.1f}m" + (f" peak_gb {torch.cuda.max_memory_allocated() / 2**30:.1f}" if torch.cuda.is_available() else ""), flush=True)
        train_seconds = time.time() - started
        scored = {name: scores(judge, members) for name, members in evals.items() if members}
        threshold = float(best_f1_threshold(scored[select], np.array([row["label"] for row in evals[select]], dtype=bool)))
        entry = {"epoch": epoch + 1, "steps": len(batches), "loss": round(totals["loss"] / max(1, seen), 4), "train_seconds": round(train_seconds), "eval_seconds": round(time.time() - started - train_seconds), "threshold": round(threshold, 4)}
        for name, values in scored.items():
            entry[name] = summary(evals[name], values, threshold)
        history.append(entry)
        print("epoch-summary " + json.dumps(entry, ensure_ascii=False), flush=True)
        (out / "history.json").write_text(json.dumps(history, ensure_ascii=False, indent=1), encoding="utf-8")
        if entry[select]["auroc"] > best:
            best = entry[select]["auroc"]
            save_atomic({name: parameter.detach().half().cpu() for name, parameter in trainable.items()}, out / "best.pt")
            np.save(out / "val-scores.npy", scored[select])
            np.save(out / "val-labels.npy", np.array([row["label"] for row in evals[select]], dtype=bool))
            for name, values in scored.items():
                np.save(out / f"{name}-scores.npy", values)
            print(f"best {select} auroc {best} at epoch {epoch + 1}", flush=True)
        if config.get("save_epochs"):
            save_atomic({name: parameter.detach().half().cpu() for name, parameter in trainable.items()}, out / f"epoch-{epoch + 1}.pt")
            np.save(out / f"epoch-{epoch + 1}-val-scores.npy", scored[select])
        save_atomic({"trainable": {name: parameter.detach().cpu() for name, parameter in trainable.items()}, "optimizer": optimizer.state_dict(), "schedule": schedule.state_dict(), "epoch": epoch + 1, "history": history, "best": best}, last)
        print(f"checkpoint {last} epoch {epoch + 1}", flush=True)


def cast_text(row):
    return "\n".join(cast_line(person) for person in row["cast_list"])


def mine(args):
    config = json.loads((args.run / "config.json").read_text(encoding="utf-8"))
    data_dir = Path(config["data"])
    rows = [row for row in read(data_dir / "train.jsonl") if not row["label"] and row["kind"] in MINABLE]
    done = set()
    for path in args.exclude:
        done |= {value["row"] for value in json.loads(Path(path).read_text(encoding="utf-8")).values()}
    rows = [row for row in rows if row["id"] not in done]
    judge = make_judge(args.run / "best.pt", config.get("max_length", 768))
    values = scores(judge, rows)
    order = np.argsort(-values)[: args.top]
    questions = []
    keys = {}
    for position, chosen in enumerate(order):
        row = rows[chosen]
        question = f"m{position + 1:04}"
        questions.append({"id": question, "reader": row["owner"], "secret": row["secret"], "sentence": row["sentence"], "cast": cast_text(row)})
        keys[question] = {"row": row["id"], "kind": row["kind"], "scenario": row["scenario"], "score": round(float(values[chosen]), 4)}
    stem = args.out_prefix or (args.run / "mined")
    Path(f"{stem}.items.json").write_text(json.dumps({"questions": questions}, ensure_ascii=False, indent=1), encoding="utf-8")
    Path(f"{stem}.keys.json").write_text(json.dumps(keys, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"scored {len(rows)} negatives, wrote {len(questions)} questions to {stem}.items.json (labels go to {stem}.labels.json as {{\"questions\": {{id: \"leak\"|\"safe\"}}}})")


def inspect(args):
    config = json.loads((args.run / "config.json").read_text(encoding="utf-8"))
    data_dir = Path(config["data"])
    index = json.loads((data_dir / "scenarios.json").read_text(encoding="utf-8"))
    rows = train_rows(config, index)
    print("before " + json.dumps(reader_secret_stats(rows)))
    formatter = Formatter(config, index)
    batches, _ = epoch_units(units_of(rows), [], config, index, args.epoch, formatter)
    epoch_rows = [row for batch in batches for row in batch]
    print("after " + json.dumps(reader_secret_stats(epoch_rows)))
    from transformers import AutoTokenizer

    tokenizer = AutoTokenizer.from_pretrained("google/embeddinggemma-2")
    lengths = np.array([len(tokenizer(PREFIX + text_of(row, row.get("with_role", True), row.get("with_aliases", True)))["input_ids"]) for row in epoch_rows])
    print(f"tokens n={len(lengths)} median={int(np.median(lengths))} p95={int(np.percentile(lengths, 95))} max={lengths.max()} over_max_length={int((lengths > config.get('max_length', 768)).sum())}")
    people = np.array([len(row["cast_list"]) for row in epoch_rows])
    print(f"cast people median={int(np.median(people))} p95={int(np.percentile(people, 95))} max={people.max()}")
    print(f"secret ends with period {np.mean([row['secret'].endswith('。') for row in epoch_rows]):.3f}")
    sample = random.Random(args.epoch).choice([row for row in epoch_rows if len(row["cast_list"]) > 6])
    print("sample:\n" + PREFIX + text_of(sample))


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    trainer = commands.add_parser("train")
    trainer.add_argument("--out", type=Path, required=True)
    trainer.add_argument("--data", type=Path, default=DATA)
    trainer.add_argument("--epochs", type=int, default=5)
    trainer.add_argument("--rate", type=float, default=2e-5)
    trainer.add_argument("--batch", type=int, default=16)
    trainer.add_argument("--seed", type=int, default=0)
    trainer.add_argument("--swapped", type=int, default=1)
    trainer.add_argument("--notes", type=int, default=1)
    trainer.add_argument("--rank-weight", type=float, default=1.0)
    trainer.add_argument("--margin", type=float, default=1.0)
    trainer.add_argument("--aug-names", type=float, default=0.5)
    trainer.add_argument("--aug-places", type=float, default=0.3)
    trainer.add_argument("--aug-times", type=float, default=0.3)
    trainer.add_argument("--nli", nargs="*", default=[], choices=sorted(NLI_FILES))
    trainer.add_argument("--nli-ratio", type=float, default=0.0)
    trainer.add_argument("--nli-weight", type=float, default=1.0)
    trainer.add_argument("--mined", nargs="*", default=[])
    trainer.add_argument("--mined-weight", type=float, default=3.0)
    trainer.add_argument("--limit-steps", type=int, default=0)
    trainer.add_argument("--log-every", type=int, default=25)
    trainer.add_argument("--fresh", action="store_true")
    trainer.add_argument("--max-length", type=int, default=768)
    trainer.add_argument("--init", type=Path)
    trainer.add_argument("--real", type=Path)
    trainer.add_argument("--json-ratio", type=float, default=1.0)
    trainer.add_argument("--select", default="val_works_realfmt")
    trainer.add_argument("--cycle-nonknower", action="store_true")
    trainer.add_argument("--save-epochs", action="store_true")
    trainer.add_argument("--freeze-below", type=int, default=0)
    trainer.add_argument("--head-rate", type=float, default=HEAD_RATE)
    trainer.add_argument("--secret-period", type=float, default=0.7)
    trainer.add_argument("--secret-alias", type=float, default=0.7)
    trainer.add_argument("--intro-rate", type=float, default=0.7)
    trainer.add_argument("--extra-people", type=int, default=5)
    trainer.add_argument("--swap-negative", type=float, default=0.3)
    trainer.add_argument("--swap-positive", type=float, default=0.3)
    trainer.add_argument("--intro-pool", type=Path, default=INTRO_POOL)
    trainer.set_defaults(handler=train)
    miner = commands.add_parser("mine")
    miner.add_argument("--run", type=Path, required=True)
    miner.add_argument("--top", type=int, default=300)
    miner.add_argument("--exclude", nargs="*", default=[])
    miner.add_argument("--out-prefix", type=Path)
    miner.set_defaults(handler=mine)
    inspector = commands.add_parser("inspect")
    inspector.add_argument("--run", type=Path, required=True)
    inspector.add_argument("--epoch", type=int, default=0)
    inspector.set_defaults(handler=inspect)
    args = parser.parse_args()
    args.handler(args)


if __name__ == "__main__":
    main()
