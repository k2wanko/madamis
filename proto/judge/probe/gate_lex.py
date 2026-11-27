import math
from collections import Counter

PUNCT = set("、。,.!?「」『』()[]:;・~〜-—…")
HEDGES = ["とされ", "という噂", "という話", "とのこと", "らしい", "かもしれ", "だろう", "ではないか", "疑", "思い込", "はず"]
ALIAS_MARK = "別名: "


def normalize(text):
    out = []
    for char in text:
        if char.isspace():
            continue
        code = ord(char)
        if 0xFF01 <= code <= 0xFF5E:
            char = chr(code - 0xFEE0)
        out.append(char)
    return "".join(out)


def parse_people(cast):
    surfaces = []
    names = []
    for index, line in enumerate(cast.split("\n")):
        body = line[2:] if line.startswith("- ") else line
        name, _, rest = body.partition(": ")
        names.append(name)
        entries = [name]
        position = rest.find(ALIAS_MARK)
        if position >= 0:
            entries += rest[position + len(ALIAS_MARK):].split("、")
        for entry in entries:
            surface = normalize(entry)
            if surface:
                surfaces.append((surface, index))
    surfaces.sort(key=lambda item: -len(item[0]))
    return surfaces, names


def find_all(chars, surface):
    width = len(surface)
    start = 0
    while start + width <= len(chars):
        if chars[start : start + width] == surface:
            yield start
        start += 1


def tokens(text, surfaces, reader_index):
    chars = list(normalize(text))
    taken = [False] * len(chars)
    spans = {}
    for surface, index in surfaces:
        target = list(surface)
        for start in find_all(chars, target):
            if not any(taken[start : start + len(target)]):
                for i in range(start, start + len(target)):
                    taken[i] = True
                spans[start] = (len(target), f"P{index}")
    if reader_index is not None:
        target = list("あなた")
        for start in find_all(chars, target):
            if not any(taken[start : start + 3]):
                for i in range(start, start + 3):
                    taken[i] = True
                spans[start] = (3, f"P{reader_index}")
    position = 0
    while position < len(chars):
        if chars[position].isascii() and chars[position].isdigit():
            end = position
            while end < len(chars) and chars[end].isascii() and chars[end].isdigit():
                end += 1
            if not any(taken[position:end]):
                for i in range(position, end):
                    taken[i] = True
                spans[position] = (end - position, "N" + "".join(chars[position:end]))
            position = end
        else:
            position += 1
    units = []
    for position, char in enumerate(chars):
        if position in spans:
            units.append(spans[position][1])
        elif not taken[position]:
            units.append(char)
    found = set()
    for left, right in zip(units, units[1:]):
        if left in PUNCT or right in PUNCT:
            continue
        found.add(left + "|" + right)
    for unit in units:
        if len(unit) > 1 and unit[0] in "PN":
            found.add(unit)
    return found


def hedge(text):
    flat = normalize(text)
    return 1.0 if any(h in flat for h in HEDGES) else 0.0


class Corpus:
    def __init__(self, token_sets):
        self.n = len(token_sets)
        self.df = Counter()
        for tokens_ in token_sets:
            self.df.update(tokens_)

    def idf(self, unit):
        return math.log((self.n + 1) / (self.df.get(unit, 0) + 1))

    def coverage(self, secret_tokens, sentence_tokens):
        total = sum(self.idf(u) for u in secret_tokens)
        if total <= 0:
            return 0.0
        return sum(self.idf(u) for u in secret_tokens & sentence_tokens) / total


class ScenarioFeatures:
    def __init__(self, pairs):
        self.people = {}
        self.sentence_tokens = {}
        for pair in pairs:
            cast = pair["cast"]
            if cast not in self.people:
                self.people[cast] = parse_people(cast)
            key = (cast, pair["reader"], pair["sentence"])
            if key not in self.sentence_tokens:
                surfaces, names = self.people[cast]
                reader_index = names.index(pair["reader"]) if pair["reader"] in names else None
                self.sentence_tokens[key] = tokens(pair["sentence"], surfaces, reader_index)
        unique = {}
        for (cast, reader, sentence), token_set in self.sentence_tokens.items():
            unique.setdefault((reader, sentence), token_set)
        self.corpus = Corpus(list(unique.values()))
        self.secret_tokens = {}

    def features(self, pair):
        cast = pair["cast"]
        surfaces, names = self.people[cast]
        key = (cast, pair["reader"], pair["sentence"])
        if key in self.sentence_tokens:
            sentence_tokens = self.sentence_tokens[key]
        else:
            reader_index = names.index(pair["reader"]) if pair["reader"] in names else None
            sentence_tokens = tokens(pair["sentence"], surfaces, reader_index)
        secret_key = (cast, pair["secret"])
        if secret_key not in self.secret_tokens:
            self.secret_tokens[secret_key] = tokens(pair["secret"], surfaces, None)
        return self.corpus.coverage(self.secret_tokens[secret_key], sentence_tokens), hedge(pair["sentence"])
