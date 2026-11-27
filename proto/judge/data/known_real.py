import json
from pathlib import Path

DATA = Path(__file__).resolve().parent
DUMPS = DATA / "gate" / "dumps"
LABELING = DATA / "labeling"


def main():
    documents = []
    keys = {}
    for path in sorted(DUMPS.glob("*.json")):
        dump = json.loads(path.read_text(encoding="utf-8"))
        for doc_index, doc in enumerate(dump["documents"]):
            if not doc["reader"]:
                continue
            known = [{"id": index, "text": secret["text"]} for index, secret in enumerate(dump["secrets"]) if doc["reader"] in secret["knowers"]]
            if not known:
                continue
            doc_id = f"d{len(documents) + 1:03d}"
            documents.append({"doc": doc_id, "work": path.stem, "reader": doc["reader"], "cast": doc["cast"], "known_secrets": known, "sentences": [{"n": n, "text": sentence["text"]} for n, sentence in enumerate(doc["sentences"])]})
            keys[doc_id] = {"work": path.stem, "doc_index": doc_index, "file": doc["file"], "reader": doc["reader"]}
    LABELING.mkdir(exist_ok=True)
    (LABELING / "known-real.items.json").write_text(json.dumps({"documents": documents}, ensure_ascii=False, indent=1), encoding="utf-8")
    (LABELING / "known-real.keys.json").write_text(json.dumps(keys, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"documents {len(documents)} sentences {sum(len(doc['sentences']) for doc in documents)} known secrets {sum(len(doc['known_secrets']) for doc in documents)}")


if __name__ == "__main__":
    main()
