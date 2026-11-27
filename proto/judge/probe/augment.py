import re

SURNAMES = [
    "相沢", "秋山", "安藤", "石川", "市川", "今井", "岩田", "上野", "内田", "江口", "大塚", "岡本", "小川", "奥村", "加藤", "金子",
    "川口", "菊池", "北村", "木下", "工藤", "久保", "熊谷", "黒田", "小池", "小松", "近藤", "斉藤", "坂口", "桜井", "佐野", "柴田",
    "島田", "杉山", "須藤", "関口", "高木", "高橋", "竹内", "田中", "谷口", "千葉", "土屋", "中島", "永井", "中村", "西田", "野口",
    "橋本", "長谷川", "服部", "浜田", "平野", "広瀬", "福田", "藤井", "古川", "星野", "細川", "堀内", "前田", "松尾", "丸山", "三浦",
    "水野", "宮崎", "村上", "望月", "森田", "安田", "山口", "横山", "吉川", "和田", "渡部", "荒木", "飯田", "大野", "神田", "原口",
]
GIVEN_MALE = [
    "明", "篤史", "勇", "一郎", "栄治", "修", "和也", "克己", "健太", "浩二", "聡", "茂", "俊介", "正", "拓也", "忠", "剛", "直樹",
    "信夫", "博", "誠一", "学", "稔", "康弘", "豊", "亮", "辰吉", "源三", "清次", "伊織", "大介", "啓介", "宗次", "文雄", "義信", "隆",
]
GIVEN_FEMALE = [
    "葵", "明美", "彩", "郁子", "恵子", "加奈", "京子", "久美", "早苗", "幸子", "静香", "順子", "千尋", "智子", "直美", "菜々", "春香",
    "久子", "文江", "真理", "美咲", "結衣", "陽子", "由紀", "玲奈", "和子", "花", "桃子", "百合", "楓", "絹", "梅", "弥生", "小夜",
]
FEMALE_ENDINGS = tuple("子美恵香奈菜江代乃花華葉織穂帆ねみなかりこ絵里紀希沙咲綾妙凛渚遥琴海夏帆緒衣")
KANA_PARTS = [
    "アルベルト", "ベアトリス", "カミーユ", "ダニエル", "エミール", "フランツ", "ガブリエル", "ハンナ", "イザベル", "ジュリアン", "カール", "レオン",
    "マルセル", "ニコラ", "オスカー", "パウラ", "ルドルフ", "ソフィア", "テオ", "ウルスラ", "ヴィクトル", "ブラント", "コール", "デュボワ",
    "エッカート", "フォレスト", "グラント", "ハリス", "アイゼン", "ジェンキンス", "クラウス", "ローレンツ", "メイヤー", "ノーマン", "オルセン",
    "ペトロフ", "クイン", "ロッシ", "シュミット", "トレス", "ウェーバー", "ヴォルフ",
]
DIGITS = "〇一二三四五六七八九"
KANJI_NUMBER = r"[〇一二三四五六七八九十]{1,3}"
WIDE = str.maketrans("０１２３４５６７８９", "0123456789")
CLOCK = re.compile(
    r"(?P<ampm>午前|午後)?(?P<h>[0-9０-９]{1,2}|" + KANJI_NUMBER + r")(?P<s1>\s*)時(?!間|代|期|的|点|計|中|停|保|金|帰|預|折|々)"
    r"(?:(?P<half>半)|(?P<s2>\s*)(?P<m>[0-9０-９]{1,2}|" + KANJI_NUMBER + r")(?P<s3>\s*)分)?"
)
COLON = re.compile(r"(?<![0-9:])(?P<h>[01]?[0-9]|2[0-3]):(?P<m>[0-5][0-9])(?![0-9])")
SHIFTS = [-3, -2, -1, 1, 2, 3]


def kanji_value(text):
    if "十" not in text:
        value = 0
        for char in text:
            value = value * 10 + DIGITS.index(char)
        return value
    tens, _, ones = text.partition("十")
    if len(tens) > 1 or len(ones) > 1:
        return None
    return (DIGITS.index(tens) if tens else 1) * 10 + (DIGITS.index(ones) if ones else 0)


def kanji_text(value):
    if value < 10:
        return DIGITS[value]
    tens, ones = divmod(value, 10)
    return ("" if tens == 1 else DIGITS[tens]) + "十" + (DIGITS[ones] if ones else "")


def number_value(text):
    if text[0] in DIGITS or text[0] == "十":
        return kanji_value(text)
    return int(text.translate(WIDE))


def number_like(value, original):
    if original[0] in DIGITS or original[0] == "十":
        return kanji_text(value)
    plain = str(value)
    if original != original.translate(WIDE):
        plain = plain.translate(str.maketrans("0123456789", "０１２３４５６７８９"))
    return plain


def canonical_hour(text):
    value = number_value(text)
    return value is not None and number_like(value, text) == text


class Clock:
    def __init__(self, shift):
        self.shift = shift

    def hours(self, text):
        found = []
        for match in CLOCK.finditer(text):
            if not canonical_hour(match["h"]):
                continue
            hour = number_value(match["h"])
            if match["ampm"]:
                if not 0 <= hour <= 12:
                    continue
                hour = hour % 12 + (12 if match["ampm"] == "午後" else 0)
            found.append(hour)
        for match in COLON.finditer(text):
            found.append(int(match["h"]))
        return found

    def fits(self, texts):
        return all(0 <= hour + self.shift <= 23 for text in texts for hour in self.hours(text))

    def clock_replace(self, match):
        if not canonical_hour(match["h"]):
            return match.group(0)
        hour = number_value(match["h"])
        prefix = match["ampm"] or ""
        if prefix:
            if not 0 <= hour <= 12:
                return match.group(0)
            full = hour % 12 + (12 if prefix == "午後" else 0) + self.shift
            prefix = "午後" if full >= 12 else "午前"
            shown = full - 12 if full >= 12 else full
            if shown == 0 and match["ampm"] == "午後" and hour == 12:
                shown = 12
        else:
            shown = hour + self.shift
        tail = match.group(0)[match.end("s1") - match.start(0) :]
        return prefix + number_like(shown, match["h"]) + match["s1"] + tail

    def colon_replace(self, match):
        width = len(match["h"])
        return str(int(match["h"]) + self.shift).zfill(width) + ":" + match["m"]

    def apply(self, text):
        return COLON.sub(self.colon_replace, CLOCK.sub(self.clock_replace, text))


HONORIFICS = {"", "さん", "様", "さま", "君", "くん", "ちゃん", "殿", "氏"}


def given_pool(given):
    return GIVEN_FEMALE if given.endswith(FEMALE_ENDINGS) or all("ぁ" <= char <= "ん" for char in given) else GIVEN_MALE


def split_at(person):
    name = person["name"]
    prefix = 0
    suffix = len(name)
    for alias in person.get("aliases", []):
        if alias.startswith(name):
            continue
        for size in range(len(name) - 1, 1, -1):
            if alias.startswith(name[:size]):
                prefix = max(prefix, size)
                break
        for start in range(1, len(name)):
            tail = name[start:]
            if alias.startswith(tail) and (len(tail) >= 2 or alias[len(tail):] in HONORIFICS):
                suffix = min(suffix, start)
                break
    if prefix:
        return prefix
    return suffix if suffix < len(name) else 0


def name_parts(person, surnames=()):
    name = person["name"]
    if "・" in name:
        return [part for part in name.split("・") if part], "・"
    split = split_at(person)
    if not split:
        split = next((len(surname) for surname in surnames if name.startswith(surname) and len(surname) < len(name)), 0)
    if not split:
        return [name], ""
    return [name[:split], name[split:]], ""


def surnames_of(cast):
    found = []
    for person in cast:
        parts, glue = name_parts(person)
        if not glue and len(parts) == 2:
            found.append(parts[0])
    return sorted(set(found), key=len, reverse=True)


def people_of(cast):
    surnames = surnames_of(cast)
    return [(person, *name_parts(person, surnames)) for person in cast]


class Renamer:
    def __init__(self, cast, places, rng, names=True, places_rate=True, clock=None, texts=()):
        self.mapping = {}
        joined = "\n".join(texts)
        self.old = {person["name"] for person in cast} | {part for _, parts, _ in people_of(cast) for part in parts}
        if names:
            self.rename(cast, rng, joined)
        if places_rate:
            self.move(places, cast, rng, joined)
        self.clock = clock
        self.pattern = re.compile("|".join(re.escape(key) for key in sorted(self.mapping, key=len, reverse=True))) if self.mapping else None

    def fresh(self, pool, rng, joined, taken):
        choices = [item for item in pool if item not in joined and item not in taken and not any(old in item for old in self.old) and not any(item in other or other in item for other in taken)]
        if not choices:
            return None
        return rng.choice(choices)

    def rename(self, cast, rng, joined):
        part_map = {}
        taken = set()
        people = people_of(cast)
        for person, parts, glue in people:
            if len(parts) == 1 and not glue:
                continue
            for position, part in enumerate(parts):
                if part in part_map:
                    continue
                pool = KANA_PARTS if glue else (SURNAMES if position == 0 else given_pool(part))
                new = self.fresh(pool, rng, joined, taken)
                if new is None:
                    return
                part_map[part] = new
                taken.add(new)
        mapping = dict(part_map)
        for person, parts, glue in people:
            if len(parts) == 1 and not glue:
                surname = self.fresh(SURNAMES, rng, joined, taken)
                taken.add(surname)
                given = self.fresh(given_pool(person["name"]), rng, joined, taken)
                if surname is None or given is None:
                    return
                taken.add(given)
                mapping[person["name"]] = surname + given
            else:
                mapping[person["name"]] = glue.join(part_map[part] for part in parts)
        self.mapping = {old: new for old, new in mapping.items() if old != new}

    def move(self, places, cast, rng, joined):
        names = sorted(self.old)
        movable = [place for place in places if place and not any(name in place for name in names) and place not in self.mapping]
        movable = [place for place in movable if not any(place != other and (place in other or other in place) for other in movable)]
        if len(movable) < 2:
            return
        shuffled = movable[:]
        for _ in range(10):
            rng.shuffle(shuffled)
            if any(old != new for old, new in zip(movable, shuffled)):
                break
        values = set(self.mapping.values())
        for old, new in zip(movable, shuffled):
            if old != new and not any(new in value or value in new for value in values):
                self.mapping[old] = new

    def text(self, value):
        if self.pattern is not None:
            value = self.pattern.sub(lambda match: self.mapping[match.group(0)], value)
        if self.clock is not None:
            value = self.clock.apply(value)
        return value

    def row(self, row):
        out = dict(row)
        for key in ["owner", "secret", "sentence", "note"]:
            if key in out:
                out[key] = self.text(out[key])
        out["cast_list"] = [{"name": self.text(person["name"]), "role": self.text(person["role"]), "aliases": [self.text(alias) for alias in person["aliases"]]} for person in row["cast_list"]]
        return out


def texts_of(rows):
    texts = []
    for row in rows:
        texts += [row["owner"], row["secret"], row["sentence"], row.get("note", "")]
        for person in row["cast_list"]:
            texts += [person["name"], person["role"], *person["aliases"]]
    return texts


def augment(rows, places, rng, names_rate, places_rate, times_rate):
    texts = texts_of(rows)
    clock = None
    if rng.random() < times_rate:
        for shift in rng.sample(SHIFTS, len(SHIFTS)):
            candidate = Clock(shift)
            if candidate.fits(texts):
                clock = candidate
                break
    renamer = Renamer(rows[0]["cast_list"], places, rng, rng.random() < names_rate, rng.random() < places_rate, clock, texts)
    return [renamer.row(row) for row in rows], renamer


YOU = "あなた"
MAX_CAST = 11


def surfaces_of(person):
    return [person["name"], *person["aliases"]]


def mentioned(person, text):
    return any(surface and surface in text for surface in surfaces_of(person))


def swap_reader(rows, knowers, rng, negative_rate, positive_rate):
    lead = rows[0]
    cast = lead["cast_list"]
    if lead["kind"] == "natural_negative" and len(rows) == 1:
        if rng.random() >= negative_rate:
            return rows
        candidates = [person["name"] for person in cast if person["name"] != lead["owner"] and mentioned(person, lead["secret"])]
    elif lead["label"] and (lead["kind"].startswith("injected_") or lead["kind"] == "pair_leak"):
        if any(YOU in row["sentence"] for row in rows) or rng.random() >= positive_rate:
            return rows
        candidates = [person["name"] for person in cast if person["name"] != lead["owner"] and person["name"] not in knowers]
    else:
        return rows
    if not candidates:
        return rows
    reader = rng.choice(candidates)
    return [{**row, "owner": reader, "swapped_reader": True} for row in rows]


def name_parts_of(person):
    return [alias for alias in person["aliases"] if alias and alias != person["name"] and alias in person["name"]]


def shorten_secret(secret, cast, rng, period_rate, alias_rate):
    if rng.random() < alias_rate:
        for person in sorted(cast, key=lambda person: -len(person["name"])):
            parts = name_parts_of(person)
            if parts and person["name"] in secret:
                secret = secret.replace(person["name"], rng.choice(parts))
    if secret.endswith("。") and rng.random() < period_rate:
        secret = secret[:-1]
    return secret


def with_intro(person, rng, intro_pool, intro_rate):
    if not intro_pool or rng.random() >= intro_rate:
        return dict(person)
    count = rng.choice([1, 2])
    extra = [sentence.rstrip("。") for sentence in rng.sample(intro_pool, min(count, len(intro_pool)))]
    return {**person, "role": "。".join([person["role"], *extra]) if person["role"] else "。".join(extra)}


def clashes(person, cast, texts):
    mine = set(surfaces_of(person)) | set(people_of([person])[0][1])
    theirs = set()
    for other in cast:
        theirs |= set(surfaces_of(other)) | set(people_of([other])[0][1])
    for a in mine:
        for b in theirs:
            if a and b and (a in b or b in a):
                return True
    return any(surface and surface in text for surface in mine for text in texts)


def extend_cast(rows, rng, others, intro_pool, intro_rate, extra_max):
    cast = [with_intro(person, rng, intro_pool, intro_rate) for person in rows[0]["cast_list"]]
    texts = [text for row in rows for text in (row["secret"], row["sentence"], row.get("note", ""))]
    wanted = min(rng.randint(0, extra_max), MAX_CAST - len(cast)) if others else 0
    added = []
    for _ in range(wanted * 5):
        if len(added) >= wanted:
            break
        candidate = rng.choice(others)
        if clashes(candidate, cast + added, texts):
            continue
        added.append(with_intro(candidate, rng, intro_pool, intro_rate))
    cast = cast + added
    rng.shuffle(cast)
    return cast


def real_format(rows, rng, others, intro_pool, options):
    cast = extend_cast(rows, rng, others, intro_pool, options["intro_rate"], options["extra_people"])
    secret = shorten_secret(rows[0]["secret"], rows[0]["cast_list"], rng, options["secret_period"], options["secret_alias"])
    return [{**row, "secret": secret, "cast_list": cast} for row in rows]


def reader_in_secret(row):
    reader = next((person for person in row["cast_list"] if person["name"] == row["owner"]), None)
    return reader is not None and mentioned(reader, row["secret"])
