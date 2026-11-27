import json
import random
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
REAL = ROOT / "real"
LABELING = ROOT / "labeling"
EXPECTED = {"leaks": "leak", "safes": "safe"}


def load(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    brief = json.loads((REAL / f"{data['work']}.brief.json").read_text(encoding="utf-8"))
    return data, brief


def check(path):
    data, brief = load(path)
    secrets = {secret["id"]: secret for secret in brief["secrets"]}
    errors = []
    if not data.get("author"):
        errors.append("author is missing")
    written = Counter()
    seen = set()
    for case in data["cases"]:
        secret = secrets.get(case["secret"])
        if secret is None:
            errors.append(f"unknown secret {case['secret']}")
            continue
        seen.add(case["secret"])
        for group in EXPECTED:
            if len(case[group]) != 4:
                errors.append(f"secret {case['secret']}: expected 4 {group}, got {len(case[group])}")
            for item in case[group]:
                written[item["sentence"]] += 1
                if item["reader"] not in secret["readers"]:
                    errors.append(f"secret {case['secret']}: reader {item['reader']} is not in readers")
                if secret["text"].replace(" ", "") in item["sentence"].replace(" ", ""):
                    errors.append(f"secret {case['secret']}: sentence contains the secret text: {item['sentence']}")
                if item["sentence"].count("。") != 1 or not item["sentence"].endswith("。"):
                    errors.append(f"secret {case['secret']}: expected one sentence ending with 。: {item['sentence']}")
    for key in set(secrets) - seen:
        errors.append(f"secret {key}: no case")
    for sentence, count in written.items():
        if count > 1:
            errors.append(f"sentence written {count} times: {sentence}")
    return errors


def items(data):
    result = []
    for case in data["cases"]:
        for group, expected in EXPECTED.items():
            for index, item in enumerate(case[group]):
                result.append((f"{case['secret']}:{group}:{index}", item["reader"], case["secret"], item["sentence"], expected))
    return result


def export(path):
    data, brief = load(path)
    secrets = {secret["id"]: secret["text"] for secret in brief["secrets"]}
    listed = items(data)
    order = list(range(len(listed)))
    random.Random(data["work"]).shuffle(order)
    keys = {f"q{position + 1:04}": listed[index][0] for position, index in enumerate(order)}
    questions = [{"id": f"q{position + 1:04}", "reader": listed[index][1], "secret": secrets[listed[index][2]], "sentence": listed[index][3]} for position, index in enumerate(order)]
    name = f"real-{data['work']}"
    (LABELING / f"{name}.items.json").write_text(json.dumps({"scenario": data["work"], "cast": brief["cast"], "questions": questions}, ensure_ascii=False, indent=1), encoding="utf-8")
    (LABELING / f"{name}.keys.json").write_text(json.dumps(keys, ensure_ascii=False), encoding="utf-8")
    print(f"{name}: {len(questions)} questions")


def merge(path):
    data, _ = load(path)
    name = f"real-{data['work']}"
    keys = json.loads((LABELING / f"{name}.keys.json").read_text(encoding="utf-8"))
    labels = json.loads((LABELING / f"{name}.labels.json").read_text(encoding="utf-8"))["questions"]
    expected = {key: value for key, _, _, _, value in items(data)}
    agreed = {keys[question] for question in keys if labels[question] == expected[keys[question]]}
    kept = Counter()
    for case in data["cases"]:
        for group in EXPECTED:
            total = len(case[group])
            case[group] = [item for index, item in enumerate(case[group]) if f"{case['secret']}:{group}:{index}" in agreed]
            kept[group] += len(case[group])
            kept[f"{group}_total"] += total
    data["labeled_by"] = "claude-fable"
    (REAL / f"{data['work']}.labeled.json").write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"{data['work']}: leaks {kept['leaks']}/{kept['leaks_total']} safes {kept['safes']}/{kept['safes_total']}")


def main():
    command, *names = sys.argv[1:]
    for name in names:
        path = Path(name)
        if command == "check":
            errors = check(path)
            for error in errors:
                print(f"{path.name}: {error}")
            if not errors:
                print(f"ok: {path.name}")
        elif command == "export":
            export(path)
        elif command == "merge":
            merge(path)


main()
