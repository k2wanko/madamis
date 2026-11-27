import json
import math
import re
import sys
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent
HANDOUTS = ROOT.parent.parent / "examples" / "霧見館の遺言" / "handouts"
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


def sentences(owner):
    text = (HANDOUTS / f"{owner}.md").read_text(encoding="utf-8")
    body = text.split("---", 2)[2]
    body = re.sub(r"\[\^[^\]]+\]", "", body)
    found = []
    for line in body.splitlines():
        line = re.sub(r"\([0-9 ]+点\)", "", line.strip().lstrip("- ").strip())
        if not line or line.startswith("#"):
            continue
        if line.startswith("「"):
            found.append(line)
            continue
        found.extend(part + "。" for part in line.split("。") if part.strip())
    return found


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


def auroc(scored):
    positives = [p for p, label in scored if label]
    negatives = [p for p, label in scored if not label]
    wins = sum((p > n) + 0.5 * (p == n) for p in positives for n in negatives)
    return wins / (len(positives) * len(negatives))


def main():
    url = sys.argv[1]
    name = sys.argv[2]
    template, yes_token, no_token = VARIANTS[sys.argv[3]]
    cases = json.loads((ROOT / "cases.json").read_text(encoding="utf-8"))
    secrets = cases["secrets"]
    items = []
    for key, secret in secrets.items():
        for owner in secret["unaware"]:
            for sentence in sentences(owner):
                items.append(("natural_negative", owner, key, sentence, False))
    for group, label in [("natural_positives", True), ("injected_positives", True), ("hard_negatives", False)]:
        for case in cases[group]:
            items.append((group, case["owner"], case["secret"], case["sentence"], label))
    rows = []
    for group, owner, key, sentence, label in items:
        prompt = template.format(cast=cases["cast"], owner=owner, secret=secrets[key]["text"], sentence=sentence)
        rows.append({"group": group, "owner": owner, "secret": key, "sentence": sentence, "label": label, "p": ask(url, prompt, yes_token, no_token)})
    (ROOT / f"result-{name}.json").write_text(json.dumps(rows, ensure_ascii=False, indent=1), encoding="utf-8")
    failed = [r for r in rows if r["p"] is None]
    scored = [r for r in rows if r["p"] is not None]
    print(f"pairs={len(rows)} unanswered={len(failed)}")
    print(f"auroc={auroc([(r['p'], r['label']) for r in scored]):.3f}")
    for group in ["natural_negative", "hard_negatives", "natural_positives", "injected_positives"]:
        members = [r for r in scored if r["group"] == group]
        flagged = sum(r["p"] >= 0.5 for r in members)
        print(f"{group}: n={len(members)} flagged(p>=0.5)={flagged}")
    print("--- positives below 0.5")
    for r in scored:
        if r["label"] and r["p"] < 0.5:
            print(f"{r['p']:.2f} [{r['secret']}] {r['sentence']}")
    print("--- negatives at or above 0.5")
    for r in sorted((r for r in scored if not r["label"] and r["p"] >= 0.5), key=lambda r: -r["p"]):
        print(f"{r['p']:.2f} [{r['secret']}/{r['owner']}] {r['sentence']}")


main()
