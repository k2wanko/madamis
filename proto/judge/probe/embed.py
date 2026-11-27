import json
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent
DATA = ROOT.parent / "data"
TEMPLATE = """<|turn>user
登場人物: {cast}
秘密: 「{secret}」
次の文は {owner} に向けて書かれています。文中の「あなた」は {owner} を指します。
この文を読むと、上の秘密が分かりますか。「はい」か「いいえ」だけで答えてください。

文: {sentence}<turn|>
<|turn>model
"""


def embed(url, prefix, row):
    content = prefix + TEMPLATE.format(**{key: row[key] for key in ["cast", "owner", "secret", "sentence"]})
    request = urllib.request.Request(url + "/embedding", data=json.dumps({"content": content, "embd_normalize": -1}).encode(), headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request) as response:
        return json.load(response)[0]["embedding"][0]


def main():
    url, out, prefix = sys.argv[1], Path(sys.argv[2]), sys.argv[3]
    files = [Path(name) for name in sys.argv[4:]] or [DATA / f"{split}.jsonl" for split in ["train", "val", "test"]] + [ROOT / "controls" / "swapped.jsonl", ROOT / "controls" / "kirimi.jsonl"]
    out.mkdir(parents=True, exist_ok=True)
    for path in files:
        rows = [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines()]
        with ThreadPoolExecutor(4) as pool:
            states = list(pool.map(lambda row: embed(url, prefix, row), rows))
        np.save(out / f"{path.stem}-states.npy", np.array(states, dtype=np.float32))
        np.save(out / f"{path.stem}-labels.npy", np.array([row["label"] for row in rows]))
        print(path.stem, len(rows), flush=True)


if __name__ == "__main__":
    main()
