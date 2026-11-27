import json
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
LABELING = ROOT / "labeling"
EXPECTED = {"injected": "leak", "hard_negatives": "safe"}


def authored(data):
    items = []
    for group, expected in EXPECTED.items():
        for index, case in enumerate(data[group]):
            items.append((f"{group}:{index}", case["owner"], case["secret"], case["sentence"], expected))
    for index, case in enumerate(data.get("pairs", [])):
        items.append((f"pairs:{index}:leak", case["owner"], case["secret"], case["leak"], "leak"))
        items.append((f"pairs:{index}:safe", case["owner"], case["secret"], case["safe"], "safe"))
    return items


def export(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    secrets = {secret["id"]: secret for secret in data["secrets"]}
    items = authored(data)
    order = list(range(len(items)))
    random.Random(data["id"]).shuffle(order)
    keys = {f"q{position + 1:03}": items[index][0] for position, index in enumerate(order)}
    questions = [{"id": f"q{position + 1:03}", "reader": items[index][1], "secret": secrets[items[index][2]]["text"], "sentence": items[index][3]} for position, index in enumerate(order)]
    handouts = []
    for handout in data["handouts"]:
        unknown = [{"id": key, "text": secret["text"]} for key, secret in secrets.items() if handout["owner"] not in secret["knowers"]]
        handouts.append({"reader": handout["owner"], "unknown_secrets": unknown, "sentences": [{"n": number, "text": sentence} for number, sentence in enumerate(handout["sentences"])]})
    LABELING.mkdir(exist_ok=True)
    (LABELING / f"{data['id']}.items.json").write_text(json.dumps({"scenario": data["id"], "setting": data["setting"], "cast": data["cast"], "questions": questions, "handouts": handouts}, ensure_ascii=False, indent=1), encoding="utf-8")
    (LABELING / f"{data['id']}.keys.json").write_text(json.dumps(keys), encoding="utf-8")
    print(f"{data['id']}: {len(questions)} questions, {len(handouts)} handouts")


def merge(path, out):
    data = json.loads(path.read_text(encoding="utf-8"))
    keys = json.loads((LABELING / f"{data['id']}.keys.json").read_text(encoding="utf-8"))
    labels = json.loads((LABELING / f"{data['id']}.labels.json").read_text(encoding="utf-8"))
    expected = {key: value for key, _, _, _, value in authored(data)}
    missing = set(keys) - set(labels["questions"])
    if missing:
        sys.exit(f"{data['id']}: labels missing for {sorted(missing)[:5]}")
    agreed = {keys[question]: labels["questions"][question] == expected[keys[question]] for question in keys}
    before = {group: len(data[group]) for group in [*EXPECTED, "pairs"] if group in data}
    for group in EXPECTED:
        data[group] = [case for index, case in enumerate(data[group]) if agreed[f"{group}:{index}"]]
    if "pairs" in data:
        data["pairs"] = [case for index, case in enumerate(data["pairs"]) if agreed[f"pairs:{index}:leak"] and agreed[f"pairs:{index}:safe"]]
    handouts = {handout["owner"]: handout["sentences"] for handout in data["handouts"]}
    known = {(case["owner"], case["secret"], case["sentence"]) for case in data["ambiguous"]}
    flagged = 0
    for leak in labels.get("handout_leaks", []):
        entry = (leak["reader"], leak["secret"], handouts[leak["reader"]][leak["n"]])
        if entry not in known:
            known.add(entry)
            data["ambiguous"].append({"owner": entry[0], "secret": entry[1], "sentence": entry[2]})
            flagged += 1
    data["labeled_by"] = labels.get("labeled_by", "claude")
    out.mkdir(parents=True, exist_ok=True)
    (out / path.name).write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
    kept = " ".join(f"{group}={len(data[group])}/{count}" for group, count in before.items())
    print(f"{data['id']}: kept {kept} handout_leaks={flagged}")


def main():
    command, *rest = sys.argv[1:]
    if command == "export":
        for name in rest:
            export(Path(name))
    elif command == "merge":
        *names, out = rest
        for name in names:
            merge(Path(name), Path(out))


main()
