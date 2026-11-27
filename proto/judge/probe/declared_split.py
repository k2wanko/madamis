import json
import re
import sys
from pathlib import Path

JUDGE = Path(__file__).resolve().parent.parent
PATTERN = re.compile(r"warning\[declared-not-told\]: (.+?) は秘密「(.+?)」を知っているはずだが")


def main():
    reports = Path(sys.argv[1])
    untold = {tuple(item) for item in json.loads((JUDGE / "data" / "labeling" / "known-real.untold.json").read_text(encoding="utf-8"))}
    result = {}
    for path in sorted(reports.glob("*.txt")):
        work = path.stem
        found = PATTERN.findall(path.read_text(encoding="utf-8"))
        expected_untold = sum(1 for item in untold if item[0] == work)
        inside = sum((work, reader, secret) in untold for reader, secret in found)
        result[work] = {"declared_not_told": len(found), "in_untold": inside, "other": len(found) - inside, "untold_pairs_in_work": expected_untold}
    total = {key: sum(entry[key] for entry in result.values()) for key in ["declared_not_told", "in_untold", "other", "untold_pairs_in_work"]}
    print(json.dumps({"works": result, "total": total}, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
