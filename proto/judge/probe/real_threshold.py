import argparse
import hashlib
import json
import sqlite3
from collections import defaultdict
from pathlib import Path

import numpy as np

from gate_fit import build_pairs, render

JUDGE = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--dumps", type=Path, default=JUDGE / "data" / "gate" / "dumps")
    parser.add_argument("--works", nargs="*", default=[])
    parser.add_argument("--quantile", type=float, default=0.01)
    parser.add_argument("--write", type=Path)
    args = parser.parse_args()

    probe = json.loads(args.probe.read_text(encoding="utf-8"))
    weights = np.array(probe["weights"])
    db = sqlite3.connect(str(args.cache))
    rows, _, _ = build_pairs(args.dumps)
    rows = [row for row in rows if row["reader"] and (not args.works or row["scenario"] in args.works)]
    for row in rows:
        text = render(probe["template"], row["reader"], row["cast"], row["secret"], row["sentence"])
        found = db.execute("select v from e where k = ?", (hashlib.sha1(text.encode("utf-8")).hexdigest(),)).fetchone()
        row["score"] = float(np.frombuffer(found[0], dtype=np.float32) @ weights + probe["bias"])

    best_per_declaration = defaultdict(lambda: -np.inf)
    tells = []
    nonknower = []
    for row in rows:
        if row["reader"] in row["knowers"]:
            key = (row["scenario"], row["reader"], row["secret_index"])
            best_per_declaration[key] = max(best_per_declaration[key], row["score"])
            if row["mark"] == "tells":
                tells.append(row["score"])
        else:
            nonknower.append(row["score"])
    declared = np.array(sorted(best_per_declaration.values()))
    tells = np.array(sorted(tells))
    nonknower = np.array(sorted(nonknower))
    candidate = float(np.quantile(declared, args.quantile))
    report = {
        "works": sorted({row["scenario"] for row in rows}),
        "current_threshold": probe["threshold"],
        "declarations": len(declared),
        "declarations_below_current": int((declared < probe["threshold"]).sum()),
        "declared_best_quantiles": {str(q): float(np.quantile(declared, q)) for q in [0, 0.01, 0.05, 0.1, 0.5]},
        "tells": {"n": len(tells), "min": float(tells.min()) if len(tells) else None, "median": float(np.median(tells)) if len(tells) else None},
        "nonknower": {"n": len(nonknower), "p99": float(np.quantile(nonknower, 0.99)), "p999": float(np.quantile(nonknower, 0.999)), "max": float(nonknower.max())},
        "candidate": candidate,
        "declarations_below_candidate": int((declared < candidate).sum()),
        "nonknower_above_candidate": int((nonknower >= candidate).sum()),
    }
    print(json.dumps(report, ensure_ascii=False, indent=1))
    if args.write:
        args.write.write_text(json.dumps({**probe, "threshold": candidate}, ensure_ascii=False), encoding="utf-8")


if __name__ == "__main__":
    main()
