import json
import random
import sys
import tempfile
from pathlib import Path

PROBE = Path(__file__).resolve().parent
DATA = PROBE.parent / "data"
sys.path.insert(0, str(DATA))

import build_real
import grade
from eg2_tune import PREFIX, text_of
from gate_fit import build_pairs, render

WORK = "雪見酒の宿"


def fake_labeled(directory):
    dump = json.loads((DATA / "gate" / "dumps" / f"{WORK}.json").read_text(encoding="utf-8"))
    secret = dump["secrets"][0]
    reader = next(doc["reader"] for doc in dump["documents"] if doc["reader"] and doc["reader"] not in secret["knowers"])
    data = {"work": WORK, "cases": [{"secret": 0, "leaks": [{"reader": reader, "sentence": "テスト用の伝わる文。"}], "safes": [{"reader": reader, "sentence": "テスト用の伝わらない文。", "why": "test"}]}]}
    (directory / f"{WORK}.labeled.json").write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    return secret, reader


def test_text_matches_gate_render():
    probe = {"template": PREFIX + "読み手: {owner}\n登場人物:\n{cast}\n秘密: {secret}\n文: {sentence}{note}"}
    rows, _, _ = build_pairs(DATA / "gate" / "dumps")
    expected = {render(probe["template"], row["reader"], row["cast"], row["secret"], row["sentence"]) for row in rows if row["scenario"] == WORK and row["reader"]}
    made, _ = build_real.work_rows(DATA / "gate" / "dumps" / f"{WORK}.json", set(), build_real.Scorer(None, None), random.Random(0), 0, 1.0)
    pairs = [row for row in made if row["kind"] in ("real_tell", "real_nonknower")]
    assert pairs
    for row in pairs:
        text = PREFIX + text_of(row)
        assert text == build_real.model_text(row["owner"], row["cast_text"], row["secret"], row["sentence"])
        assert text in expected


def test_labeled_and_dropped():
    with tempfile.TemporaryDirectory() as name:
        directory = Path(name)
        secret, reader = fake_labeled(directory)
        original = build_real.REAL
        build_real.REAL = directory
        try:
            all_rows, _ = build_real.work_rows(DATA / "gate" / "dumps" / f"{WORK}.json", set(), build_real.Scorer(None, None), random.Random(0), 0, 1.0)
            negatives = [row for row in all_rows if row["kind"] == "real_nonknower"]
            dump = json.loads((DATA / "gate" / "dumps" / f"{WORK}.json").read_text(encoding="utf-8"))
            doc_index = next(index for index, doc in enumerate(dump["documents"]) if doc["reader"] == negatives[0]["owner"])
            sentence_index = [sentence["text"] for sentence in dump["documents"][doc_index]["sentences"]].index(negatives[0]["sentence"])
            secret_index = int(negatives[0]["secret_id"][1:])
            dropped = {(WORK, doc_index, sentence_index, secret_index)}
            fewer, _ = build_real.work_rows(DATA / "gate" / "dumps" / f"{WORK}.json", dropped, build_real.Scorer(None, None), random.Random(0), 0, 1.0)
        finally:
            build_real.REAL = original
        kinds = [row["kind"] for row in all_rows]
        assert kinds.count("real_leak") == 1 and kinds.count("real_safe") == 1
        assert sum(row["kind"] == "real_nonknower" for row in fewer) == len(negatives) - 1
        leak = next(row for row in all_rows if row["kind"] == "real_leak")
        assert leak["label"] and leak["secret"] == secret["text"] and leak["owner"] == reader
        assert not any(row["owner"] in json.loads(json.dumps(secret))["knowers"] and row["kind"] == "real_nonknower" and row["secret"] == secret["text"] for row in all_rows)


def test_grade_narrow_with_labeled():
    with tempfile.TemporaryDirectory() as name:
        directory = Path(name)
        secret, reader = fake_labeled(directory)
        original = grade.REAL
        grade.REAL = directory
        try:
            works, spec = grade.load_set("val")
            narrowed_works, narrowed = grade.narrow(works, spec, ["雪見酒の宿", "星降る天文台の沈黙", "神楽の夜、十の面"], True)
            items, problems = grade.expectations(narrowed_works, narrowed)
            full_works, full = grade.narrow(works, spec, [], False)
        finally:
            grade.REAL = original
        assert sorted(narrowed_works) == sorted(["雪見酒の宿", "星降る天文台の沈黙", "神楽の夜、十の面"])
        assert not problems, problems
        assert any(item["sentence"] == "テスト用の伝わる文。" and item["kind"] == "paraphrase" and item["reader"] == reader for item in items)
        assert len(full_works) == 10 and sum(len(entries) for entries in full.values()) == 32


def test_known_tells_merge():
    path = DATA / "gate" / "dumps" / f"{WORK}.json"
    dump = json.loads(path.read_text(encoding="utf-8"))
    base, _ = build_real.work_rows(path, set(), build_real.Scorer(None, None), random.Random(0), 0, 0.0)
    marked = [(row["owner"], row["sentence"], row["secret_id"]) for row in base if row["kind"] == "real_tell"]
    extra = set()
    overlap = set()
    for doc_index, doc in enumerate(dump["documents"]):
        if not doc["reader"]:
            continue
        known = [index for index, secret in enumerate(dump["secrets"]) if doc["reader"] in secret["knowers"]]
        tells = {(mark["sentence"], mark["secret"]) for mark in doc["marks"] if mark["kind"] == "tells"}
        for n, sentence in enumerate(doc["sentences"]):
            for index in known:
                key = (WORK, doc_index, n, index)
                if (sentence["text"], index) in tells:
                    overlap.add(key)
                elif not extra:
                    extra.add(key)
    merged, _ = build_real.work_rows(path, set(), build_real.Scorer(None, None), random.Random(0), 0, 0.0, frozenset(extra | overlap))
    assert sum(row["kind"] == "real_tell" for row in merged) == len(marked) + 1


if __name__ == "__main__":
    test_known_tells_merge()
    test_text_matches_gate_render()
    test_labeled_and_dropped()
    test_grade_narrow_with_labeled()
    print("ok")
