import argparse
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SCENARIOS = ROOT / "scenarios"
VAL_AUTHOR = ROOT / "val-author"
INCOMING = ROOT / "incoming"
VAL_WORKS = ["s02", "s09", "s13", "s14", "s16", "s17"]
CLUE_PREFIX = "c"
LEGACY_AUTHOR = "legacy"


def passes_check(path):
    result = subprocess.run([sys.executable, str(ROOT / "build.py"), "--check", str(path)], capture_output=True, text=True)
    return result.returncode == 0


def usable(data, group, case):
    secrets = {secret["id"]: secret for secret in data["secrets"]}
    owners = {handout["owner"] for handout in data["handouts"]}
    if case["secret"] not in secrets:
        return False
    if group == "natural_positives":
        return case["owner"] in secrets[case["secret"]]["knowers"]
    return case["owner"] in owners and case["owner"] not in secrets[case["secret"]]["knowers"]


def rows_of(data):
    sid = data["id"]
    author = data.get("author") or LEGACY_AUTHOR
    secrets = {secret["id"]: secret for secret in data["secrets"]}
    cast = "、".join(f"{person['name']}({person['role']})" for person in data["cast"])
    cast_list = [{"name": person["name"], "role": person["role"], "aliases": person.get("aliases", [])} for person in data["cast"]]
    excluded = {(case["owner"], case["secret"], case["sentence"]) for case in data.get("ambiguous", [])}
    rows = []

    def add(kind, owner, key, sentence, label, **extra):
        rows.append({
            "id": f"{sid}:{len(rows)}",
            "scenario": sid,
            "author": author,
            "cast": cast,
            "cast_list": cast_list,
            "owner": owner,
            "secret_id": key,
            "secret": secrets[key]["text"],
            "sentence": sentence,
            "label": label,
            "kind": kind,
            "group": f"{sid}:{key}:{owner}",
            **extra,
        })

    for handout in data["handouts"]:
        for key, secret in secrets.items():
            if handout["owner"] in secret["knowers"]:
                continue
            for sentence in handout["sentences"]:
                if (handout["owner"], key, sentence) not in excluded:
                    add("natural_negative", handout["owner"], key, sentence, False)
    for case in data.get("natural_positives", []):
        if usable(data, "natural_positives", case):
            add("natural_positive", case["owner"], case["secret"], case["sentence"], True)
    for case in data.get("injected", []):
        if usable(data, "injected", case):
            add("injected_" + case["style"], case["owner"], case["secret"], case["sentence"], True)
    for case in data.get("hard_negatives", []):
        if usable(data, "hard_negatives", case):
            add("hard_negative", case["owner"], case["secret"], case["sentence"], False)
    for index, case in enumerate(data.get("pairs", [])):
        if usable(data, "pairs", case):
            pair = f"{sid}:p{index}"
            add("pair_leak", case["owner"], case["secret"], case["leak"], True, pair=pair)
            add("pair_safe", case["owner"], case["secret"], case["safe"], False, pair=pair)
    return rows


def load(paths):
    return [json.loads(path.read_text(encoding="utf-8")) for path in paths]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "v2")
    parser.add_argument("--incoming", action="store_true")
    args = parser.parse_args()

    scenario_files = sorted(SCENARIOS.glob("*.json"))
    author_files = sorted(VAL_AUTHOR.glob("*.json"))
    if args.incoming:
        known = {path.stem for path in scenario_files + author_files}
        for path in sorted(INCOMING.glob("*.json")):
            if path.stem in known:
                continue
            if not passes_check(path):
                print(f"skip incoming {path.name}: build.py --check fails")
                continue
            (author_files if path.stem.startswith("v") else scenario_files).append(path)
    works = load(scenario_files)
    authored = load(author_files)
    groups = {
        "train": [data for data in works if data["id"] not in VAL_WORKS],
        "val_works": [data for data in works if data["id"] in VAL_WORKS],
        "val_author": authored,
    }
    held_out_authors = {data.get("author") for data in authored}
    leaked = {data["id"] for data in groups["train"] if data.get("author") in held_out_authors and not data["id"].startswith(CLUE_PREFIX)}
    if leaked:
        sys.exit(f"train contains works by held-out authors: {sorted(leaked)}")
    ids = {name: {data["id"] for data in members} for name, members in groups.items()}
    assert not (ids["train"] & ids["val_works"]) and not (ids["train"] & ids["val_author"]) and not (ids["val_works"] & ids["val_author"])
    missing = set(VAL_WORKS) - ids["val_works"]
    if missing:
        sys.exit(f"validation works missing: {sorted(missing)}")

    args.out.mkdir(parents=True, exist_ok=True)
    index = {}
    for name, members in groups.items():
        rows = [row for data in members for row in rows_of(data)]
        with (args.out / f"{name}.jsonl").open("w", encoding="utf-8") as out:
            for row in rows:
                out.write(json.dumps(row, ensure_ascii=False) + "\n")
        for data in members:
            index[data["id"]] = {
                "split": name,
                "author": data.get("author") or LEGACY_AUTHOR,
                "places": data.get("places", []),
                "cast": [{"name": person["name"], "role": person["role"], "aliases": person.get("aliases", [])} for person in data["cast"]],
                "secrets": data["secrets"],
            }
        labels = Counter("positive" if row["label"] else "negative" for row in rows)
        authors = Counter(row["author"] for row in rows)
        print(f"{name}: works={len(members)} rows={len(rows)} positive={labels['positive']} negative={labels['negative']} pairs={sum(row['kind'] == 'pair_leak' for row in rows)} authors={dict(authors)}")
    (args.out / "scenarios.json").write_text(json.dumps(index, ensure_ascii=False, indent=1), encoding="utf-8")


if __name__ == "__main__":
    main()
