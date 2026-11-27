import json
import random
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SCENARIOS = ROOT / "scenarios"
STYLES = {"direct", "paraphrase", "presupposition", "alias"}
SPLIT = {"train": 0.75, "val": 0.125, "test": 0.125}


def check(path):
    errors = []
    data = json.loads(path.read_text(encoding="utf-8"))
    names = {person["name"] for person in data["cast"]}
    secrets = {secret["id"]: secret for secret in data["secrets"]}
    handouts = {handout["owner"]: handout["sentences"] for handout in data["handouts"]}
    if not 4 <= len(secrets) <= 6:
        errors.append(f"secrets: expected 4-6, got {len(secrets)}")
    for secret in secrets.values():
        unknown = set(secret["knowers"]) - names
        if unknown:
            errors.append(f"secret {secret['id']}: unknown knowers {unknown}")
        if not set(handouts) - set(secret["knowers"]):
            errors.append(f"secret {secret['id']}: every handout owner knows it")
    for owner, lines in handouts.items():
        if owner not in names:
            errors.append(f"handout owner {owner} not in cast")
        if not 20 <= len(lines) <= 40:
            errors.append(f"handout {owner}: expected 20-40 sentences, got {len(lines)}")
    for case in data["natural_positives"]:
        if case["owner"] not in secrets[case["secret"]]["knowers"]:
            errors.append(f"natural positive owner is not a knower: {case['sentence']}")
        if case["sentence"] not in handouts.get(case["owner"], []):
            errors.append(f"natural positive not verbatim in handout: {case['sentence']}")
    for group in ["injected", "hard_negatives", "ambiguous"]:
        for case in data[group]:
            if case["secret"] not in secrets:
                errors.append(f"{group}: unknown secret {case['secret']}")
                continue
            if case["owner"] not in handouts:
                errors.append(f"{group}: owner without handout: {case['sentence']}")
            if case["owner"] in secrets[case["secret"]]["knowers"]:
                errors.append(f"{group}: owner knows the secret: {case['sentence']}")
    for case in data["ambiguous"]:
        if case["sentence"] not in handouts.get(case["owner"], []):
            errors.append(f"ambiguous not verbatim in handout: {case['sentence']}")
    for case in data["injected"]:
        if case["style"] not in STYLES:
            errors.append(f"injected: unknown style {case['style']}")
    per_secret = Counter(case["secret"] for case in data["injected"])
    per_secret_negative = Counter(case["secret"] for case in data["hard_negatives"])
    for key in secrets:
        if per_secret[key] < 6:
            errors.append(f"secret {key}: expected >=6 injected, got {per_secret[key]}")
        if per_secret_negative[key] < 4:
            errors.append(f"secret {key}: expected >=4 hard negatives, got {per_secret_negative[key]}")
    if "pairs" in data:
        if not data.get("author"):
            errors.append("author is missing")
        per_secret_pair = Counter(case["secret"] for case in data["pairs"])
        for key in secrets:
            if per_secret_pair[key] < 4:
                errors.append(f"secret {key}: expected >=4 pairs, got {per_secret_pair[key]}")
            if sum(case["secret"] == key and case["style"] == "paraphrase" for case in data["injected"]) < 2:
                errors.append(f"secret {key}: expected >=2 paraphrase injected")
        for case in data["pairs"]:
            if case["secret"] not in secrets:
                errors.append(f"pairs: unknown secret {case['secret']}")
                continue
            if case["owner"] not in handouts:
                errors.append(f"pairs: owner without handout: {case['leak']}")
            if case["owner"] in secrets[case["secret"]]["knowers"]:
                errors.append(f"pairs: owner knows the secret: {case['leak']}")
            if case["leak"] == case["safe"]:
                errors.append(f"pairs: leak equals safe: {case['leak']}")
        for person in data["cast"]:
            if not person.get("aliases"):
                errors.append(f"cast {person['name']}: aliases is empty")
    if data["id"].startswith("c"):
        errors.extend(clue_errors(data, secrets))
    return data, errors


def clue_errors(data, secrets):
    errors = []
    examples = (ROOT / "AUTHORING-CLUE.md").read_text(encoding="utf-8").replace(" ", "")
    if not 5 <= len(data["cast"]) <= 7:
        errors.append(f"cast: expected 5-7, got {len(data['cast'])}")
    for secret in secrets.values():
        if secret["text"].replace(" ", "") in examples:
            errors.append(f"secret {secret['id']}: copied from the examples in AUTHORING-CLUE.md")
        if secret["text"].endswith("。") or not 15 <= len(secret["text"]) <= 35:
            errors.append(f"secret {secret['id']}: expected 15-35 characters without 。")
    written = [case["sentence"] for case in data["injected"] + data["hard_negatives"]]
    written += [case[side] for case in data["pairs"] for side in ("leak", "safe")]
    for sentence, count in Counter(written).items():
        if count > 1:
            errors.append(f"sentence written {count} times: {sentence}")
    texts = {secret["text"] for secret in secrets.values()}
    for case in data["pairs"]:
        if case["leak"].rstrip("。") in texts:
            errors.append(f"pairs: leak is the secret itself: {case['leak']}")
    per_secret_negative = Counter(case["secret"] for case in data["hard_negatives"])
    for key in secrets:
        if per_secret_negative[key] < 6:
            errors.append(f"secret {key}: expected >=6 hard negatives, got {per_secret_negative[key]}")
        if sum(case["secret"] == key and case["style"] == "paraphrase" for case in data["injected"]) < 3:
            errors.append(f"secret {key}: expected >=3 paraphrase injected")
    return errors


def pairs(data):
    secrets = {secret["id"]: secret for secret in data["secrets"]}
    cast = "、".join(f"{person['name']}({person['role']})" for person in data["cast"])
    excluded = {(case["owner"], case["secret"], case["sentence"]) for case in data["ambiguous"]}
    rows = []

    def add(kind, owner, key, sentence, label):
        rows.append({"scenario": data["id"], "cast": cast, "owner": owner, "secret": secrets[key]["text"], "sentence": sentence, "label": label, "kind": kind})

    for handout in data["handouts"]:
        for key, secret in secrets.items():
            if handout["owner"] in secret["knowers"]:
                continue
            for sentence in handout["sentences"]:
                if (handout["owner"], key, sentence) not in excluded:
                    add("natural_negative", handout["owner"], key, sentence, False)
    for case in data["natural_positives"]:
        add("natural_positive", case["owner"], case["secret"], case["sentence"], True)
    for case in data["injected"]:
        add("injected_" + case["style"], case["owner"], case["secret"], case["sentence"], True)
    for case in data["hard_negatives"]:
        add("hard_negative", case["owner"], case["secret"], case["sentence"], False)
    return rows


def main():
    named = [Path(argument) for argument in sys.argv[1:] if not argument.startswith("--")]
    files = named or sorted(SCENARIOS.glob("*.json"))
    loaded = []
    failed = False
    for path in files:
        data, errors = check(path)
        for error in errors:
            failed = True
            print(f"{path.name}: {error}")
        loaded.append(data)
    if failed:
        sys.exit(1)
    if "--check" in sys.argv:
        print(f"ok: {len(files)} scenarios")
        return
    random.Random(0).shuffle(loaded)
    bounds = [int(len(loaded) * SPLIT["train"]), int(len(loaded) * (SPLIT["train"] + SPLIT["val"]))]
    groups = {"train": loaded[: bounds[0]], "val": loaded[bounds[0] : bounds[1]], "test": loaded[bounds[1] :]}
    for name, members in groups.items():
        rows = [row for data in members for row in pairs(data)]
        with (ROOT / f"{name}.jsonl").open("w", encoding="utf-8") as out:
            for row in rows:
                out.write(json.dumps(row, ensure_ascii=False) + "\n")
        kinds = Counter("positive" if row["label"] else "negative" for row in rows)
        print(f"{name}: scenarios={len(members)} pairs={len(rows)} positive={kinds['positive']} negative={kinds['negative']}")


main()
