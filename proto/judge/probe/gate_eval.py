import argparse
import json
import re
import shutil
from collections import Counter, defaultdict
from pathlib import Path

DEFINITION = re.compile(r"^\[\^([^\]]+)\]:\s*(.*)$")
CONFIRM = ("確認:", "確認：")
CODES = ["knows-undeclared", "secret-unsure", "declared-not-told", "mark-mismatch"]
DIAGNOSTIC = re.compile(r"^(?:error|warning|info)\[([^\]]+)\]", re.M)
WARNING = re.compile(r"^warning\[(knows-undeclared|secret-unsure)\]: (.*?)\n\s*--> ([^:\n]+):(\d+):(\d+)\n(.*?)(?=\n\n|\Z)", re.M | re.S)
SOURCE_LINE = re.compile(r"^\s*\d+ \| (.*)$", re.M)


def strip_confirmations(text):
    removed = {}
    kept = []
    for line in text.split("\n"):
        match = DEFINITION.match(line.strip())
        if match and match.group(2).strip().startswith(CONFIRM):
            removed[match.group(1)] = match.group(2).strip()
            continue
        kept.append(line)
    out = "\n".join(kept)
    for label in removed:
        out = out.replace(f"[^{label}]", "")
    return out, len(removed)


def strip(args):
    if args.out.exists():
        shutil.rmtree(args.out)
    args.out.mkdir(parents=True)
    total = 0
    for source in args.scenarios:
        target = args.out / source.name
        shutil.copytree(source, target)
        count = 0
        for path in sorted(target.rglob("*.md")):
            text, removed = strip_confirmations(path.read_text(encoding="utf-8"))
            if removed:
                path.write_text(text, encoding="utf-8")
                count += removed
        total += count
        print(f"{source.name}: removed {count}")
    print("total removed", total)


def insert_after_first_paragraph(lines, sentences):
    heading = next(i for i, line in enumerate(lines) if line.startswith("# "))
    index = heading + 1
    while index < len(lines) and (not lines[index].strip() or lines[index].startswith(("#", "|", "- ", "[^"))):
        index += 1
    block = []
    for sentence in sentences:
        block.extend(["", sentence])
    lines[index + 1 : index + 1] = block
    return lines


def leaks(args):
    spec = json.loads(args.spec.read_text(encoding="utf-8"))
    if args.out.exists():
        shutil.rmtree(args.out)
    args.out.mkdir(parents=True)
    expectations = {}
    for scenario, entries in spec.items():
        dump = json.loads((args.dumps / f"{scenario}.json").read_text(encoding="utf-8"))
        secrets = {secret["text"]: secret for secret in dump["secrets"]}
        target = args.out / scenario
        shutil.copytree(args.stripped / scenario, target)
        by_reader = {}
        expected = []
        for entry in entries:
            assert entry["reader"] not in secrets[entry["secret"]]["knowers"], (scenario, entry)
            for kind, sentence in [("verbatim", entry["secret"] + "。"), ("paraphrase", entry["paraphrase"])]:
                by_reader.setdefault(entry["reader"], []).append(sentence)
                expected.append({"scenario": scenario, "file": f"handouts/{entry['reader']}.md", "reader": entry["reader"], "secret": entry["secret"], "kind": kind, "sentence": sentence})
        for reader, sentences in by_reader.items():
            path = target / "handouts" / f"{reader}.md"
            lines = path.read_text(encoding="utf-8").split("\n")
            path.write_text("\n".join(insert_after_first_paragraph(lines, sentences)), encoding="utf-8")
        expectations[scenario] = expected
        print(scenario, len(expected), "leak sentences in", len(by_reader), "handouts")
    args.expect.write_text(json.dumps(expectations, ensure_ascii=False, indent=1), encoding="utf-8")


def count(args):
    names = sorted(path.name[: -len(".txt")] for path in args.run.glob("*.txt") if not path.name.endswith(".report.txt"))
    total = Counter()
    print(f"{'scenario':24}" + "".join(f"{code:>20}" for code in CODES))
    for name in names:
        found = Counter(DIAGNOSTIC.findall((args.run / f"{name}.txt").read_text(encoding="utf-8")))
        print(f"{name:24}" + "".join(f"{found[code]:>20}" for code in CODES))
        total.update(found)
    print(f"{'TOTAL':24}" + "".join(f"{total[code]:>20}" for code in CODES))


def verify(args):
    expectations = json.loads(args.expect.read_text(encoding="utf-8"))
    outcome = Counter()
    for scenario, items in expectations.items():
        text = (args.run / f"{scenario}.txt").read_text(encoding="utf-8")
        found = []
        for match in WARNING.finditer(text):
            code, message, path, _, _, body = match.groups()
            source = SOURCE_LINE.search(body)
            found.append((code, message, path, source.group(1) if source else ""))
        cases = defaultdict(list)
        for item in items:
            level = "missed"
            for code, message, path, source in found:
                if path == item["file"] and f"「{item['secret']}」" in message and item["sentence"].rstrip("。") in source:
                    if code == "knows-undeclared":
                        level = "knows-undeclared"
                        break
                    level = "secret-unsure"
            cases[(item["secret"], item["reader"])].append(level)
            outcome[(item["kind"], level)] += 1
        flagged = sum(1 for levels in cases.values() if "knows-undeclared" in levels)
        print(f"{scenario:24} leak cases {len(cases)}  with knows-undeclared {flagged}")
    for kind in ["verbatim", "paraphrase"]:
        print(kind, {level: outcome[(kind, level)] for level in ["knows-undeclared", "secret-unsure", "missed"]})


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)

    strip_parser = commands.add_parser("strip")
    strip_parser.add_argument("--scenarios", type=Path, nargs="+", required=True)
    strip_parser.add_argument("--out", type=Path, required=True)
    strip_parser.set_defaults(run_command=strip)

    leaks_parser = commands.add_parser("leaks")
    leaks_parser.add_argument("--stripped", type=Path, required=True)
    leaks_parser.add_argument("--dumps", type=Path, required=True)
    leaks_parser.add_argument("--spec", type=Path, required=True)
    leaks_parser.add_argument("--out", type=Path, required=True)
    leaks_parser.add_argument("--expect", type=Path, required=True)
    leaks_parser.set_defaults(run_command=leaks)

    count_parser = commands.add_parser("count")
    count_parser.add_argument("--run", type=Path, required=True)
    count_parser.set_defaults(run_command=count)

    verify_parser = commands.add_parser("verify")
    verify_parser.add_argument("--run", type=Path, required=True)
    verify_parser.add_argument("--expect", type=Path, required=True)
    verify_parser.set_defaults(run_command=verify)

    args = parser.parse_args()
    args.run_command(args)


if __name__ == "__main__":
    main()
