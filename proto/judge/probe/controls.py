import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent
JUDGE = ROOT.parent
OUT = ROOT / "controls"


def write(name, rows):
    OUT.mkdir(exist_ok=True)
    (OUT / f"{name}.jsonl").write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), encoding="utf-8")
    print(name, len(rows))


def swapped():
    rows = []
    test = [json.loads(line) for line in (JUDGE / "data" / "test.jsonl").read_text(encoding="utf-8").splitlines()]
    for row in test:
        if not row["label"]:
            continue
        scenario = json.loads((JUDGE / "data" / "scenarios" / f"{row['scenario']}.json").read_text(encoding="utf-8"))
        for secret in scenario["secrets"]:
            if secret["text"] != row["secret"] and row["owner"] not in secret["knowers"]:
                rows.append({**row, "secret": secret["text"], "label": False, "kind": "swapped_" + row["kind"]})
    write("swapped", rows)


def kirimi():
    cases = json.loads((JUDGE / "cases.json").read_text(encoding="utf-8"))
    scored = json.loads((JUDGE / "result-e2b-plain.json").read_text(encoding="utf-8"))
    write("kirimi", [{"scenario": "kirimi", "cast": cases["cast"], "owner": r["owner"], "secret": cases["secrets"][r["secret"]]["text"], "sentence": r["sentence"], "label": r["label"], "kind": r["group"]} for r in scored])


swapped()
kirimi()
