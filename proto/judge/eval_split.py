import json
import math
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PROMPT = """マーダーミステリーのハンドアウトを検査しています。

登場人物: {cast}
この文は {owner} に向けて書かれています。文中の「あなた」は {owner} を指します。

秘密: {secret}
文: {sentence}

質問: この文は、上の秘密の内容を事実として述べているか、知っている前提で書かれていますか。
A: はい
B: いいえ
A か B の 1 文字だけで答えてください。"""
PLAIN = """登場人物: {cast}
次の文は {owner} に向けて書かれています。文中の「あなた」は {owner} を指します。

文: {sentence}

この文を読むと、次のことが分かりますか。
「{secret}」

「はい」か「いいえ」だけで答えてください。"""
VARIANTS = {"ab": (PROMPT, "A", "B"), "plain": (PLAIN, "はい", "いいえ")}


def ask(url, prompt, yes_token, no_token):
    payload = {
        "messages": [{"role": "user", "content": prompt}],
        "max_tokens": 1,
        "temperature": 0,
        "logprobs": True,
        "top_logprobs": 20,
        "chat_template_kwargs": {"enable_thinking": False},
    }
    request = urllib.request.Request(
        url + "/v1/chat/completions",
        data=json.dumps(payload).encode(),
        headers={"Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request) as response:
        body = json.load(response)
    top = body["choices"][0]["logprobs"]["content"][0]["top_logprobs"]
    yes = sum(math.exp(t["logprob"]) for t in top if t["token"].strip() and yes_token.startswith(t["token"].strip()))
    no = sum(math.exp(t["logprob"]) for t in top if t["token"].strip() and no_token.startswith(t["token"].strip()))
    if yes + no == 0:
        return None
    return yes / (yes + no)


def main():
    url = sys.argv[1]
    name = sys.argv[2]
    out = ROOT / "results"
    out.mkdir(exist_ok=True)
    for split in ["val", "test"]:
        rows = [json.loads(line) for line in (ROOT / "data" / f"{split}.jsonl").read_text(encoding="utf-8").splitlines()]
        for variant, (template, yes_token, no_token) in VARIANTS.items():
            prompts = [template.format(**{key: row[key] for key in ["cast", "owner", "secret", "sentence"]}) for row in rows]
            with ThreadPoolExecutor(4) as pool:
                scores = list(pool.map(lambda prompt: ask(url, prompt, yes_token, no_token), prompts))
            scored = [{**row, "p": p} for row, p in zip(rows, scores)]
            (out / f"{name}-{variant}-{split}.json").write_text(json.dumps(scored, ensure_ascii=False, indent=1), encoding="utf-8")
            print(f"{name} {variant} {split}: pairs={len(scored)} unanswered={sum(p is None for p in scores)}")


main()
