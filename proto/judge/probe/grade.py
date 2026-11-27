import argparse
import hashlib
import json
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from gate_eval import CODES, DIAGNOSTIC, SOURCE_LINE, WARNING, insert_after_first_paragraph, strip_confirmations

JUDGE = Path(__file__).resolve().parent.parent
MADAMIS = JUDGE.parent.parent
EXTRACT = MADAMIS / "proto" / "extract" / "target" / "release" / "extract"
FINAL = JUDGE / "data" / "final"
VAL_LEAKS = JUDGE / "data" / "gate" / "leaks.json"
REAL = JUDGE / "data" / "real"
DUMPS = JUDGE / "data" / "gate" / "dumps"
LEVELS = ["knows-undeclared", "secret-unsure", "missed"]
MIN_PARAPHRASES = 300
PARAPHRASE_RATE = 0.9
MAX_FALSE_WARNINGS = 1


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def val_works():
    works = sorted(path for path in (MADAMIS / "scenarios").glob("*/*") if path.is_dir())
    return works + [MADAMIS / "examples" / "霧見館の遺言-v2"]


def load_set(name):
    if name == "val":
        spec = json.loads(VAL_LEAKS.read_text(encoding="utf-8"))
        works = {path.name: path for path in val_works()}
        return works, {work: spec.get(work, []) for work in works}
    works = {path.name: path for path in sorted(FINAL.iterdir()) if path.is_dir()}
    spec = {}
    for work in works:
        leaks = FINAL / f"{work}.leaks.json"
        spec[work] = json.loads(leaks.read_text(encoding="utf-8")) if leaks.exists() else []
    return works, spec


def labeled_leaks(work):
    path = REAL / f"{work}.labeled.json"
    if not path.exists():
        return []
    secrets = json.loads((DUMPS / f"{work}.json").read_text(encoding="utf-8"))["secrets"]
    data = json.loads(path.read_text(encoding="utf-8"))
    return [{"reader": leak["reader"], "secret": secrets[case["secret"]]["text"], "paraphrase": leak["sentence"]} for case in data["cases"] for leak in case["leaks"]]


def narrow(works, spec, names, labeled):
    if names:
        unknown = set(names) - set(works)
        if unknown:
            raise SystemExit(f"unknown works: {sorted(unknown)}")
        works = {name: works[name] for name in names}
        spec = {name: spec[name] for name in names}
    if labeled:
        spec = {work: entries + labeled_leaks(work) for work, entries in spec.items()}
    return works, spec


def read_secrets(work):
    secrets = {}
    for line in (work / "秘密.md").read_text(encoding="utf-8").splitlines():
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if not line.startswith("|") or len(cells) < 2 or cells[0] in ("秘密", "") or set(cells[0]) <= {"-", ":"}:
            continue
        secrets[cells[0]] = [name.strip() for name in cells[1].split("、") if name.strip()]
    return secrets


def expectations(works, spec):
    items = []
    problems = []
    for work, entries in spec.items():
        secrets = read_secrets(works[work])
        seen = set()
        for entry in entries:
            reader, secret = entry["reader"], entry["secret"]
            if secret not in secrets:
                problems.append(f"{work}: secret not in 秘密.md: {secret}")
                continue
            if reader in secrets[secret]:
                problems.append(f"{work}: {reader} knows {secret}")
                continue
            if not (works[work] / "handouts" / f"{reader}.md").exists():
                problems.append(f"{work}: no handout for {reader}")
                continue
            candidates = [("paraphrase", entry["paraphrase"])]
            if (reader, secret) not in seen:
                seen.add((reader, secret))
                candidates.insert(0, ("verbatim", secret + "。"))
            for kind, sentence in candidates:
                items.append({"id": len(items), "work": work, "file": f"handouts/{reader}.md", "reader": reader, "secret": secret, "kind": kind, "sentence": sentence})
    return items, problems


class Cache:
    def __init__(self, path, upstream):
        self.upstream = upstream
        self.lock = threading.Lock()
        self.db = sqlite3.connect(str(path), check_same_thread=False)
        self.db.execute("create table if not exists e (k text primary key, v blob)")
        self.db.commit()
        self.hits = 0
        self.misses = 0

    def get(self, body):
        key = hashlib.sha1(body).hexdigest()
        with self.lock:
            found = self.db.execute("select v from e where k = ?", (key,)).fetchone()
        if found:
            self.hits += 1
            return found[0]
        request = urllib.request.Request(self.upstream + "/embedding", data=body, headers={"Content-Type": "application/json"})
        for attempt in range(5):
            try:
                with urllib.request.urlopen(request, timeout=600) as response:
                    value = response.read()
                break
            except (urllib.error.URLError, ConnectionError):
                if attempt == 4:
                    raise
                time.sleep(1 + attempt)
        with self.lock:
            self.db.execute("insert or replace into e values (?, ?)", (key, value))
            self.db.commit()
        self.misses += 1
        return value


def serve(cache, port):
    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            try:
                value = cache.get(body)
                status = 200
            except Exception as error:
                value = json.dumps({"error": str(error)}).encode()
                status = 502
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(value)))
            self.end_headers()
            self.wfile.write(value)

        def do_GET(self):
            value = b'{"status":"ok"}'
            self.send_response(200)
            self.send_header("Content-Length", str(len(value)))
            self.end_headers()
            self.wfile.write(value)

        def log_message(self, *args):
            pass

    class Server(ThreadingHTTPServer):
        daemon_threads = True
        request_queue_size = 256

    server = Server(("127.0.0.1", port), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def start_llama(gguf, port, log):
    process = subprocess.Popen(["llama-server", "-m", str(gguf), "--embedding", "--pooling", "mean", "-c", "8192", "-np", "4", "-b", "2048", "-ub", "2048", "--port", str(port)], stdout=log, stderr=subprocess.STDOUT)
    url = f"http://127.0.0.1:{port}"
    for _ in range(600):
        if process.poll() is not None:
            raise SystemExit(f"llama-server exited with {process.returncode}; see {log.name}")
        try:
            with urllib.request.urlopen(url + "/health", timeout=2) as response:
                if response.status == 200:
                    return process, url
        except Exception:
            pass
        time.sleep(0.5)
    process.terminate()
    raise SystemExit("llama-server did not become healthy")


def run_check(directory, report, judge_url=None, probe=None):
    command = [str(EXTRACT), "check", str(directory)]
    if judge_url:
        command += ["--judge-url", judge_url, "--judge-probe", str(probe)]
    result = subprocess.run(command, capture_output=True, text=True)
    if report is not None:
        report.write_text(result.stdout + ("\n--- stderr ---\n" + result.stderr if result.stderr.strip() else ""), encoding="utf-8")
    return result


def precheck(works):
    failed = []
    for name, path in works.items():
        result = run_check(path, None)
        if result.returncode != 0:
            failed.append(name)
    return failed


def strip_into(works, target):
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True)
    removed = {}
    for name, path in works.items():
        shutil.copytree(path, target / name)
        count = 0
        for document in sorted((target / name).rglob("*.md")):
            text, found = strip_confirmations(document.read_text(encoding="utf-8"))
            if found:
                document.write_text(text, encoding="utf-8")
                count += found
        removed[name] = count
    return removed


def found_warnings(text):
    found = []
    for match in WARNING.finditer(text):
        code, message, path, _, _, body = match.groups()
        source = SOURCE_LINE.search(body)
        found.append((code, message, path, source.group(1) if source else ""))
    return found


def level_of(item, warnings):
    level = "missed"
    for code, message, path, source in warnings:
        if path == item["file"] and f"「{item['secret']}」" in message and item["sentence"].rstrip("。") in source:
            if code == "knows-undeclared":
                return code
            level = "secret-unsure"
    return level


def run_copies(label, plan, plain, out, judge_url, probe, jobs):
    root = out / label
    if root.exists():
        shutil.rmtree(root)
    root.mkdir(parents=True)
    tasks = []
    for number, (work, members) in enumerate(plan):
        copy = root / f"{number:04}-{work}"
        shutil.copytree(plain / work, copy)
        by_file = defaultdict(list)
        for item in members:
            by_file[item["file"]].append(item["sentence"])
        for relative, sentences in by_file.items():
            path = copy / relative
            lines = path.read_text(encoding="utf-8").split("\n")
            path.write_text("\n".join(insert_after_first_paragraph(lines, sentences)), encoding="utf-8")
        tasks.append((copy, members))
    levels = {}
    started = time.time()

    def one(task):
        copy, members = task
        result = run_check(copy, copy.with_suffix(".txt"), judge_url, probe)
        if "判定器" in result.stderr:
            raise SystemExit(f"extract failed on {copy}: {result.stderr[-500:]}")
        shutil.rmtree(copy)
        warnings = found_warnings(result.stdout)
        return {item["id"]: level_of(item, warnings) for item in members}

    with ThreadPoolExecutor(jobs) as pool:
        for done, result in enumerate(pool.map(one, tasks), 1):
            levels.update(result)
            if done % max(1, len(tasks) // 10) == 0 or done == len(tasks):
                print(f"  {label}: {done}/{len(tasks)} copies checked ({time.time() - started:.0f}s)", flush=True)
    return levels


def plan_all(items):
    grouped = defaultdict(list)
    for item in items:
        grouped[item["work"]].append(item)
    return list(grouped.items())


def plan_halves(items):
    plan = []
    for work, members in plan_all(items):
        plan += [(work, members[0::2]), (work, members[1::2])]
    return [(work, members) for work, members in plan if members]


def plan_single(items):
    return [(item["work"], [item]) for item in items]


def tally(items, levels, kind):
    chosen = [item for item in items if item["kind"] == kind]
    counts = Counter(levels[item["id"]] for item in chosen)
    return {"total": len(chosen), **{level: counts[level] for level in LEVELS}}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--gguf", type=Path, required=True)
    parser.add_argument("--probe", type=Path, required=True)
    parser.add_argument("--set", choices=["final", "val"], required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--isolation", choices=["auto", "all", "single"], default="auto")
    parser.add_argument("--works", nargs="*", default=[])
    parser.add_argument("--labeled", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))

    works, spec = load_set(args.set)
    if args.set == "val":
        works, spec = narrow(works, spec, args.works, args.labeled)
    if not works:
        raise SystemExit(f"no works for --set {args.set}")
    failed = precheck(works)
    if failed:
        print("these works do not pass `extract check` without AI:")
        for name in failed:
            print(f"  {name}")
        raise SystemExit(2)
    items, problems = expectations(works, spec)
    if problems:
        print("leak list problems:")
        for problem in problems:
            print(f"  {problem}")
        raise SystemExit(2)
    print(f"{len(works)} works pass extract check; {sum(item['kind'] == 'verbatim' for item in items)} verbatim and {sum(item['kind'] == 'paraphrase' for item in items)} paraphrase leak sentences", flush=True)

    plain = args.out / "plain"
    removed = strip_into(works, plain)
    stat = args.gguf.resolve().stat()
    identity = hashlib.sha1(f"{args.gguf.resolve()}:{stat.st_size}:{stat.st_mtime_ns}".encode()).hexdigest()[:12]
    log = (args.out / "llama-server.log").open("w")
    llama, upstream = start_llama(args.gguf, free_port(), log)
    cache = Cache(args.out / f"embed-cache-{identity}.sqlite", upstream)
    proxy_port = free_port()
    server = serve(cache, proxy_port)
    judge_url = f"http://127.0.0.1:{proxy_port}"
    try:
        started = time.time()
        plain_counts = {}
        reports = args.out / "plain-reports"
        reports.mkdir(exist_ok=True)

        def plain_run(name):
            result = run_check(plain / name, reports / f"{name}.txt", judge_url, args.probe)
            if "判定器" in result.stderr:
                raise SystemExit(f"extract failed on {name}: {result.stderr[-500:]}")
            return name, Counter(DIAGNOSTIC.findall(result.stdout))

        with ThreadPoolExecutor(args.jobs) as pool:
            for name, counts in pool.map(plain_run, works):
                plain_counts[name] = counts
                print(f"  plain {name}: " + " ".join(f"{code}={counts[code]}" for code in CODES), flush=True)
        print(f"plain runs done in {time.time() - started:.0f}s", flush=True)

        interference = None
        if args.isolation == "single":
            levels = run_copies("single", plan_single(items), plain, args.out, judge_url, args.probe, args.jobs)
            mode = "single"
        else:
            levels = run_copies("all", plan_all(items), plain, args.out, judge_url, args.probe, args.jobs)
            mode = "all"
            if args.isolation == "auto":
                halves = run_copies("halves", plan_halves(items), plain, args.out, judge_url, args.probe, args.jobs)
                differing = [item for item in items if levels[item["id"]] != halves[item["id"]]]
                interference = {"compared": len(items), "differing": len(differing), "examples": [{"work": item["work"], "kind": item["kind"], "sentence": item["sentence"], "all": levels[item["id"]], "halves": halves[item["id"]]} for item in differing[:10]]}
                print(f"interference check (all in one copy vs. two halves): {len(differing)}/{len(items)} verdicts differ", flush=True)
                if differing:
                    levels = run_copies("single", plan_single(items), plain, args.out, judge_url, args.probe, args.jobs)
                    mode = "single"
        print(f"embedding cache hits {cache.hits} misses {cache.misses}; total {time.time() - started:.0f}s", flush=True)
    finally:
        server.shutdown()
        llama.terminate()
        try:
            llama.wait(timeout=30)
        except subprocess.TimeoutExpired:
            llama.kill()
        log.close()

    totals = Counter()
    for counts in plain_counts.values():
        totals.update(counts)
    verbatim = tally(items, levels, "verbatim")
    paraphrase = tally(items, levels, "paraphrase")
    false_warnings = totals["knows-undeclared"] + totals["secret-unsure"]
    paraphrase_hits = paraphrase["knows-undeclared"] + paraphrase["secret-unsure"]
    paraphrase_rate = paraphrase_hits / paraphrase["total"] if paraphrase["total"] else 0.0
    verbatim_hits = verbatim["knows-undeclared"] + verbatim["secret-unsure"]
    criteria = [
        ("誤警告 (knows-undeclared + secret-unsure, 素の作品)", f"{false_warnings} (knows-undeclared {totals['knows-undeclared']}, secret-unsure {totals['secret-unsure']})", f"<= {MAX_FALSE_WARNINGS}", false_warnings <= MAX_FALSE_WARNINGS),
        ("言い換えの検出", f"{paraphrase_hits}/{paraphrase['total']} = {paraphrase_rate:.1%} (knows-undeclared {paraphrase['knows-undeclared']}, secret-unsure {paraphrase['secret-unsure']}, missed {paraphrase['missed']})", f">= {PARAPHRASE_RATE:.0%}" + (f", n >= {MIN_PARAPHRASES}" if args.set == "final" else ""), paraphrase_rate >= PARAPHRASE_RATE and (args.set != "final" or paraphrase["total"] >= MIN_PARAPHRASES)),
        ("秘密の文そのままの検出", f"{verbatim_hits}/{verbatim['total']} (knows-undeclared {verbatim['knows-undeclared']}, secret-unsure {verbatim['secret-unsure']})", "100%", verbatim["total"] > 0 and verbatim_hits == verbatim["total"]),
        ("declared-not-told (素の作品)", str(totals["declared-not-told"]), "0", totals["declared-not-told"] == 0),
    ]
    lines = [f"# grade --set {args.set}", "", f"- works: {len(works)}" + (" (" + "、".join(sorted(works)) + ")" if args.works else "") + (", paraphrases include labeled.json leaks" if args.labeled else ""), f"- gguf: {args.gguf}", f"- probe: {args.probe}", f"- isolation: {mode}" + (f" (all vs. halves: {interference['differing']}/{interference['compared']} differ)" if interference else ""), "", "| 基準 | 値 | 基準値 | 判定 |", "|---|---|---|---|"]
    lines += [f"| {name} | {value} | {target} | {'PASS' if ok else 'FAIL'} |" for name, value, target, ok in criteria]
    lines += ["", "| 作品 | 確認脚注を外した数 | " + " | ".join(CODES) + " | そのまま | 言い換え |", "|---|---|" + "---|" * len(CODES) + "---|---|"]
    for name in works:
        mine = [item for item in items if item["work"] == name]
        hit = lambda kind: f"{sum(levels[item['id']] != 'missed' for item in mine if item['kind'] == kind)}/{sum(item['kind'] == kind for item in mine)}"
        lines.append(f"| {name} | {removed[name]} | " + " | ".join(str(plain_counts[name][code]) for code in CODES) + f" | {hit('verbatim')} | {hit('paraphrase')} |")
    passed = all(ok for *_, ok in criteria)
    lines += ["", f"**{'PASS' if passed else 'FAIL'}**"]
    text = "\n".join(lines)
    print(text)
    (args.out / "summary.md").write_text(text + "\n", encoding="utf-8")
    (args.out / "summary.json").write_text(json.dumps({
        "set": args.set, "works": sorted(works), "labeled": args.labeled, "gguf": str(args.gguf), "probe": str(args.probe), "isolation": mode, "interference": interference,
        "plain": {name: dict(counts) for name, counts in plain_counts.items()}, "verbatim": verbatim, "paraphrase": paraphrase,
        "criteria": [{"name": name, "value": value, "target": target, "pass": ok} for name, value, target, ok in criteria], "pass": passed,
        "items": [{**item, "level": levels[item["id"]]} for item in items],
    }, ensure_ascii=False, indent=1), encoding="utf-8")
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
