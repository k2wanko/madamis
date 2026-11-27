import json
import sys
import time
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
STATE = """登場人物: {cast}
次の文は {owner} に向けて書かれています。文中の「あなた」は {owner} を指します。
文: {sentence}"""
VARIANTS = {
    "plain": "この文を読むと、次のことが分かりますか。「{secret}」",
    "ab": "この文は、次の秘密の内容を事実として述べているか、知っている前提で書かれていますか。秘密: {secret}",
}
SOURCES = {"val": ROOT / "data" / "val.jsonl", "test": ROOT / "data" / "test.jsonl", "kirimi": ROOT / "probe" / "controls" / "kirimi.jsonl", "swapped": ROOT / "probe" / "controls" / "swapped.jsonl"}


def decide(url, state, questions):
    request = urllib.request.Request(url + "/v1/systemone", data=json.dumps({"state": state, "questions": questions}).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request) as response:
        return json.load(response)


def main():
    url, name = sys.argv[1], sys.argv[2]
    out = ROOT / "results"
    out.mkdir(exist_ok=True)
    for split, path in SOURCES.items():
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        groups = {}
        for index, row in enumerate(rows):
            groups.setdefault((row["cast"], row["owner"], row["sentence"]), []).append(index)
        for variant, instructions in VARIANTS.items():
            scores = [None] * len(rows)
            tokens = 0

            def ask(item):
                (cast, owner, sentence), members = item
                questions = {str(index): {"type": "noul", "instructions": instructions.format(secret=rows[index]["secret"])} for index in members}
                return members, decide(url, STATE.format(cast=cast, owner=owner, sentence=sentence), questions)

            started = time.time()
            with ThreadPoolExecutor(4) as pool:
                for members, answer in pool.map(ask, groups.items()):
                    tokens += answer["usage"]["input_tokens"]
                    for index in members:
                        scores[index] = answer["answers"][str(index)]["noul"]
            elapsed = time.time() - started
            (out / f"{name}-{variant}-{split}.json").write_text(json.dumps([{**row, "p": p} for row, p in zip(rows, scores)], ensure_ascii=False, indent=1), encoding="utf-8")
            print(f"{name} {variant} {split}: pairs={len(rows)} requests={len(groups)} seconds={elapsed:.1f} pairs/s={len(rows) / elapsed:.1f} requests/s={len(groups) / elapsed:.1f} input_tokens={tokens}", flush=True)


if __name__ == "__main__":
    main()
