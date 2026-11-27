import json
import random
import re
from collections import defaultdict
from pathlib import Path

from augment import Clock, augment, extend_cast, mentioned, real_format, shorten_secret, swap_reader, with_intro
from eg2_tune import cast_line

DATA = Path(__file__).resolve().parent.parent / "data"


def data_dir():
    trial = DATA / "v2-trial"
    return trial if (trial / "train.jsonl").exists() else DATA / "v2"


def units():
    directory = data_dir()
    index = json.loads((directory / "scenarios.json").read_text(encoding="utf-8"))
    grouped = defaultdict(list)
    for name in ["train", "val_works", "val_author"]:
        for line in (directory / f"{name}.jsonl").read_text(encoding="utf-8").splitlines():
            row = json.loads(line)
            grouped[row.get("pair") or row["id"]].append(row)
    return [(rows, index[rows[0]["scenario"]]["places"]) for rows in grouped.values()]


def inverse(renamer):
    flipped = {new: old for old, new in renamer.mapping.items()}
    pattern = re.compile("|".join(re.escape(key) for key in sorted(flipped, key=len, reverse=True))) if flipped else None
    clock = Clock(-renamer.clock.shift) if renamer.clock else None

    def undo(text):
        if clock is not None:
            text = clock.apply(text)
        if pattern is not None:
            text = pattern.sub(lambda match: flipped[match.group(0)], text)
        return text

    return undo


def fields(row):
    values = [row["owner"], row["secret"], row["sentence"], row.get("note", "")]
    for person in row["cast_list"]:
        values += [person["name"], person["role"], *person["aliases"]]
    return values


def test_round_trip_and_consistency():
    checked = renamed = moved = shifted = 0
    for seed, (rows, places) in enumerate(units()):
        rng = random.Random(seed)
        augmented, renamer = augment(rows, places, rng, 1.0, 1.0, 1.0)
        undo = inverse(renamer)
        old_names = [person["name"] for person in rows[0]["cast_list"]]
        new_names = [person["name"] for person in augmented[0]["cast_list"]]
        for before, after in zip(rows, augmented):
            assert len(set(new_names)) == len(new_names)
            assert after["owner"] in new_names, (before["owner"], after["owner"], new_names)
            for original, changed in zip(fields(before), fields(after)):
                assert undo(changed) == original, (original, changed, renamer.mapping)
            if any(old in renamer.mapping for old in old_names):
                for text in [after["secret"], after["sentence"]]:
                    for old in old_names:
                        assert old not in text, (old, text)
            for old, new in zip(old_names, new_names):
                assert before["secret"].count(old) == after["secret"].count(new), (old, new, before["secret"], after["secret"])
                assert before["sentence"].count(old) == after["sentence"].count(new), (old, new, before["sentence"], after["sentence"])
        checked += 1
        renamed += any(name in renamer.mapping for name in old_names)
        moved += any(place in renamer.mapping for place in places)
        shifted += renamer.clock is not None and any(Clock(0).hours(row["secret"] + row["sentence"]) for row in rows)
    print(f"units={checked} renamed={renamed} places_moved={moved} times_shifted={shifted}")
    assert renamed > checked * 0.9


def test_clock_examples():
    clock = Clock(2)
    assert clock.apply("二十一時半に書斎へ入った。") == "二十三時半に書斎へ入った。"
    assert clock.apply("午後九時ごろ") == "午後十一時ごろ"
    assert clock.apply("21 時 34 分に戻った") == "23 時 34 分に戻った"
    assert clock.apply("20:15 に開演") == "22:15 に開演"
    assert clock.apply("一時間ほど待った。") == "一時間ほど待った。"
    assert Clock(-1).apply("午前零時") == "午前零時"
    assert not Clock(2).fits(["二十三時"])


def test_pair_shares_mapping():
    for rows, places in units():
        if len(rows) == 2:
            augmented, renamer = augment(rows, places, random.Random(1), 1.0, 1.0, 1.0)
            assert augmented[0]["secret"] == augmented[1]["secret"]
            assert augmented[0]["cast_list"] == augmented[1]["cast_list"]
            return


def test_secret_shape():
    cast = [{"name": "白川甚八", "role": "番頭", "aliases": ["甚八", "番頭さん"]}]
    assert shorten_secret("白川甚八の白手袋は血で汚れていた。", cast, random.Random(0), 1.0, 1.0) == "甚八の白手袋は血で汚れていた"
    assert shorten_secret("白川甚八の白手袋は血で汚れていた。", cast, random.Random(0), 0.0, 0.0) == "白川甚八の白手袋は血で汚れていた。"
    assert shorten_secret("番頭さんが見た。", cast, random.Random(0), 0.0, 1.0) == "番頭さんが見た。"


def test_cast_matches_dump_format():
    dump = json.loads((DATA / "gate" / "dumps" / "霧見館の遺言-v2.json").read_text(encoding="utf-8"))
    expected = dump["documents"][0]["cast"].splitlines()[0]
    person = {"name": "霧見宗一郎", "role": "館の当主", "aliases": ["宗一郎", "旦那さま"]}
    rendered = cast_line(with_intro(person, random.Random(0), ["誠の父。事件の被害者。"], 1.0))
    assert rendered == expected, (rendered, expected)
    pool = [line.strip() for line in (DATA / "intro_pool.txt").read_text(encoding="utf-8").splitlines() if line.strip()]
    line_shape = re.compile(r"^- [^:]+: [^\n]*[^。]。別名: [^\n。]+$")
    assert line_shape.match(expected)
    for seed in range(50):
        assert line_shape.match(cast_line(with_intro(person, random.Random(seed), pool, 1.0)))


def test_extended_cast():
    directory = data_dir()
    index = json.loads((directory / "scenarios.json").read_text(encoding="utf-8"))
    others = [person for key, entry in index.items() if entry["split"] == "train" for person in entry["cast"]]
    pool = [line.strip() for line in (DATA / "intro_pool.txt").read_text(encoding="utf-8").splitlines() if line.strip()]
    sizes = []
    for position, (rows, places) in enumerate(units()[:2000]):
        own = rows[0]["cast_list"]
        rng = random.Random(position)
        formatted = real_format(rows, rng, [person for person in others if person not in own], pool, {"secret_period": 0.7, "secret_alias": 0.7, "intro_rate": 0.7, "extra_people": 5})
        cast = formatted[0]["cast_list"]
        sizes.append(len(cast))
        assert len(cast) <= max(11, len(own))
        assert {person["name"] for person in own} <= {person["name"] for person in cast}
        own_names = {person["name"] for person in own}
        for person in cast:
            if person["name"] in own_names:
                continue
            for text in [rows[0]["secret"], rows[0]["sentence"]]:
                assert not mentioned(person, text), (person, text)
        assert all(row["sentence"] == before["sentence"] and row["label"] == before["label"] for row, before in zip(formatted, rows))
        assert len({json.dumps(row["cast_list"], ensure_ascii=False) for row in formatted}) == 1
    assert max(sizes) > 6


def test_reader_swap():
    swapped = {"natural_negative": 0, "positive": 0}
    for position, (rows, places) in enumerate(units()):
        lead = rows[0]
        knowers = set()
        result = swap_reader(rows, knowers, random.Random(position), 1.0, 1.0)
        changed = result[0]["owner"] != lead["owner"]
        assert len({row["owner"] for row in result}) == 1
        assert [row["label"] for row in result] == [row["label"] for row in rows]
        if lead["kind"] in ("hard_negative", "pair_safe") or (lead["kind"].startswith("natural") and len(rows) > 1):
            assert not changed
        if changed and lead["kind"] == "natural_negative":
            reader = next(person for person in lead["cast_list"] if person["name"] == result[0]["owner"])
            assert mentioned(reader, lead["secret"])
            swapped["natural_negative"] += 1
        if changed and lead["label"]:
            assert not any("あなた" in row["sentence"] for row in rows)
            swapped["positive"] += 1
    print(f"swapped {swapped}")
    assert swapped["natural_negative"] > 100 and swapped["positive"] > 100


if __name__ == "__main__":
    test_secret_shape()
    test_cast_matches_dump_format()
    test_extended_cast()
    test_reader_swap()
    test_clock_examples()
    test_pair_shares_mapping()
    test_round_trip_and_consistency()
    print("ok")
