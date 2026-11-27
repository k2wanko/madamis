import json
import random
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent
SCENARIOS = ROOT.parent / "data" / "scenarios"
NOTE = "「{surface}」は{name}を指す。"
CASTS = {}


def cast_of(row):
    if "cast_list" in row:
        return row["cast_list"]
    key = row["scenario"]
    if key not in CASTS:
        path = ROOT / "controls" / "kirimi-cast.json" if key == "kirimi" else SCENARIOS / f"{key}.json"
        loaded = json.loads(path.read_text(encoding="utf-8"))
        CASTS[key] = loaded if key == "kirimi" else loaded["cast"]
    return CASTS[key]


def mentions(sentence, cast):
    surfaces = sorted(((surface, person["name"]) for person in cast for surface in [person["name"], *person["aliases"]]), key=lambda item: -len(item[0]))
    taken = [False] * len(sentence)
    found = []
    for surface, name in surfaces:
        start = sentence.find(surface)
        while start >= 0:
            if not any(taken[start : start + len(surface)]):
                taken[start : start + len(surface)] = [True] * len(surface)
                found.append((start, surface, name))
            start = sentence.find(surface, start + 1)
    return sorted(found)


def noted(rows, seed, negatives_rate=0.1):
    chooser = random.Random(seed)
    extra = []
    for row in rows:
        cast = cast_of(row)
        found = mentions(row["sentence"], cast)
        inside = {person["name"] for person in cast if person["name"] in row["secret"]}
        outsiders = [person["name"] for person in cast if person["name"] not in inside and person["name"] != row["owner"]]
        by_alias = [(surface, name) for _, surface, name in found if surface != name]
        counts = Counter(name for _, _, name in found)
        if by_alias and (row["label"] or chooser.random() < negatives_rate):
            surface, name = chooser.choice(by_alias)
            extra.append({**row, "note": NOTE.format(surface=surface, name=name), "kind": "note_true"})
        if not row["label"]:
            continue
        for surface, name in by_alias:
            others = [other for other in outsiders if other != name]
            if not others:
                continue
            if name in inside and counts[name] == 1:
                extra.append({**row, "note": NOTE.format(surface=surface, name=chooser.choice(others)), "label": False, "kind": "note_flip"})
            elif name in inside:
                extra.append({**row, "note": NOTE.format(surface=surface, name=chooser.choice(others)), "kind": "note_partial"})
            elif name not in inside:
                extra.append({**row, "note": NOTE.format(surface=surface, name=chooser.choice(others)), "kind": "note_other"})
    return extra


def confirmations():
    source = json.loads((ROOT / "controls" / "confirm.json").read_text(encoding="utf-8"))
    cast = json.loads((ROOT / "controls" / "kirimi-cast.json").read_text(encoding="utf-8")) + source["extra_cast"]
    rows = []

    def add(kind, owner, secret, sentence, surface, name, label):
        rows.append({"scenario": "kirimi", "cast_list": cast, "owner": owner, "secret": source["secrets"][secret], "sentence": sentence, "note": NOTE.format(surface=surface, name=name), "label": label, "kind": kind})

    for owner, secret, sentence, surface, same, other in source["pairs"]:
        add("pair_same", owner, secret, sentence, surface, same, True)
        add("pair_other", owner, secret, sentence, surface, other, False)
    for owner, secret, sentence, surface, name in source["leak_kept"]:
        add("leak_kept", owner, secret, sentence, surface, name, True)
    for owner, secret, sentence, surface, name in source["negative_kept"]:
        add("negative_kept", owner, secret, sentence, surface, name, False)
    return rows
