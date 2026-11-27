use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

pub struct Options {
    pub players: usize,
    pub seed: u64,
    pub out: PathBuf,
}

pub const FAULTS: &[&str] = &[
    "two-places",
    "travel-time",
    "dead-person",
    "witness-not-there",
    "witness-nothing-to-see",
    "witness-no-sight",
    "handout-table-mismatch",
    "contradicts-timeline",
    "knows-undeclared",
    "unknown-person",
    "unknown-place",
    "unknown-card",
    "forgery-undetectable",
    "unsolvable",
    "unsolvable-if-hidden",
    "misleading-stands",
    "early-solve",
    "solved-at-start",
    "goal-unachievable",
    "card-may-remain",
    "unknown-fact",
    "innocent-accused",
    "card-unreachable",
    "rules-conflict",
    "unsolvable-if-kept",
    "unsolvable-without-trust",
    "vote-not-decisive",
    "ending-missing",
    "ending-unreadable",
    "card-condition-unreadable",
    "action-decided",
    "action-target-unreachable",
    "action-unreadable",
    "ending-missing-action",
];

const SURNAMES: &[&str] = &[
    "霧島", "白石", "早瀬", "黒田", "青木", "桐生", "水野", "柏木", "真壁", "藤堂", "久我", "篠原",
    "葛城", "鷹野", "氷室", "結城", "神崎", "東條", "九条", "宮園",
];
const GIVEN_HEADS: &[&str] = &["健", "康", "雄", "啓", "隆", "浩", "悠", "蒼", "柊", "颯", "湊", "碧"];
const GIVEN_TAILS: &[&str] = &["太", "介", "吾", "彦", "斗", "馬", "朗", "輔", "磨", "郎"];
const FIRST_PERSONS: &[&str] = &["私", "僕", "俺", "わたし"];
const ACTIVITY_ROOMS: &[&str] = &[
    "遊戯室", "図書室", "談話室", "音楽室", "喫煙室", "応接間", "撞球室", "画廊", "温室", "客間",
    "資料室", "茶室",
];
const SCENES: &[&str] = &[
    "窓の外では雨が降り続いていた。",
    "柱の時計が静かに鳴った。",
    "遠くで雷の音がした。",
    "ランプの明かりが小さく揺れていた。",
    "紅茶の香りがかすかに漂っていた。",
    "暖炉の火がはぜる音がした。",
    "誰かの笑い声が聞こえた。",
    "グラスの氷が小さく鳴った。",
    "雨の音がいっそう強くなった。",
    "古い床板がきしんだ。",
];
const PERSONAL_SECRETS: &[&str] = &[
    "{A}は{V}に多額の借金がある",
    "{A}は昔{V}の会社を追い出された",
    "{A}は偽名でこの館に来ている",
    "{A}は{V}の遺産を当てにしている",
    "{A}は{V}の隠し子である",
];
const FILLER_OBJECTS: &[&str] = &[
    "古い鍵", "銀の燭台", "破れた地図", "止まった懐中時計", "空の封筒", "色あせた写真", "切れた紐",
    "割れた眼鏡",
];
const ROOMS_PER_FLOOR: usize = 10;
const MAX_TABLE_WIDTH: usize = 76;
const HALL: &str = "1階の廊下";
const DINING: &str = "食堂";
const KITCHEN: &str = "厨房";
const STUDY: &str = "書斎";
const GARDEN: &str = "中庭";
const DAY: &str = "1日目";
const UNKNOWN_PERSON: &str = "名無し権兵衛";
const UNKNOWN_PLACE: &str = "地下の隠し部屋";
const UNKNOWN_CARD: &str = "存在しない紙片";
const ROLE: &str = "遺言の執行人";
const ACTION_FILE: &str = "アクション.md";

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        let mut state = seed ^ 0x9E37_79B9_7F4A_7C15;
        if state == 0 {
            state = 0x2545_F491_4F6C_DD1D;
        }
        let mut rng = Rng(state);
        for _ in 0..8 {
            rng.next();
        }
        rng
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> Result<&'a T, Box<dyn Error>> {
        if items.is_empty() {
            return Err("no place to inject the fault".into());
        }
        Ok(&items[self.below(items.len())])
    }
}

struct Person {
    name: String,
    given: String,
    room: String,
    intro: String,
    first_person: &'static str,
    power: u32,
}

struct Place {
    name: String,
    floor: String,
    outdoor: bool,
}

struct Link {
    a: String,
    b: String,
    door: String,
    seconds: u32,
    dotted: bool,
}

struct Event {
    start: u32,
    end: u32,
    place: String,
    text: String,
    who: Vec<usize>,
    witnesses: Vec<String>,
    action: String,
}

struct Card {
    name: String,
    place: String,
    body: String,
    shows: Vec<String>,
    forger: String,
    exposer: String,
    gate: String,
    drawers: String,
    disclosure: String,
    power: u32,
}

struct Action {
    name: String,
    actors: String,
    target: String,
    condition: String,
}

struct Secret {
    text: String,
    knowers: Vec<usize>,
    card: String,
}

struct Deduction {
    conclusion: String,
    grounds: Vec<String>,
    breaker: String,
}

struct Goal {
    person: usize,
    goal: String,
    points: u32,
    condition: String,
}

struct Scenario {
    persons: Vec<Person>,
    murderer: usize,
    accomplice: Option<usize>,
    places: Vec<Place>,
    links: Vec<Link>,
    events: Vec<Event>,
    cards: Vec<Card>,
    secrets: Vec<Secret>,
    deductions: Vec<Deduction>,
    goals: Vec<Goal>,
    action: Action,
}

fn hm(hour: u32, minute: u32) -> u32 {
    hour * 60 + minute
}

fn clock(minutes: u32) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

fn span(start: u32, end: u32) -> String {
    if start == end {
        clock(start)
    } else {
        format!("{}〜{}", clock(start), clock(end))
    }
}

fn timeline_time(start: u32, end: u32) -> String {
    format!("{DAY} {}", span(start, end))
}

fn prose_time(minutes: u32) -> String {
    match minutes % 60 {
        0 => format!("{} 時", minutes / 60),
        minute => format!("{} 時 {minute} 分", minutes / 60),
    }
}

fn display_width(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn row_width(cells: &[String]) -> usize {
    cells.iter().map(|c| display_width(c)).sum::<usize>() + 3 * cells.len() + 1
}

fn row_text(cells: &[String]) -> String {
    format!("| {} |", cells.join(" | "))
}

fn table(header: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = format!("| {} |\n", header.join(" | "));
    out.push_str(&format!("|{}\n", "---|".repeat(header.len())));
    for row in rows {
        out.push_str(&row_text(row));
        out.push('\n');
    }
    out
}

fn distances(names: &[String], links: &[Link]) -> Vec<Vec<Option<u32>>> {
    let n = names.len();
    let index = |name: &str| names.iter().position(|p| p == name);
    let mut d = vec![vec![None; n]; n];
    for (i, row) in d.iter_mut().enumerate() {
        row[i] = Some(0);
    }
    for link in links.iter().filter(|l| !l.dotted) {
        if let (Some(a), Some(b)) = (index(&link.a), index(&link.b))
            && d[a][b].is_none_or(|current| link.seconds < current)
        {
            d[a][b] = Some(link.seconds);
            d[b][a] = Some(link.seconds);
        }
    }
    for k in 0..n {
        for i in 0..n {
            for j in 0..n {
                if let (Some(x), Some(y)) = (d[i][k], d[k][j])
                    && d[i][j].is_none_or(|current| x + y < current)
                {
                    d[i][j] = Some(x + y);
                }
            }
        }
    }
    d
}

fn make_groups(mut members: Vec<usize>, rng: &mut Rng) -> Vec<Vec<usize>> {
    rng.shuffle(&mut members);
    let mut groups: Vec<Vec<usize>> = members.chunks(2).map(|c| c.to_vec()).collect();
    if groups.len() > 1 && groups.last().is_some_and(|g| g.len() == 1) {
        let last = groups.pop().unwrap();
        groups.last_mut().unwrap().extend(last);
    }
    groups
}

fn build(players: usize, seed: u64) -> Result<Scenario, Box<dyn Error>> {
    let mut givens: Vec<String> = GIVEN_HEADS
        .iter()
        .flat_map(|head| GIVEN_TAILS.iter().map(move |tail| format!("{head}{tail}")))
        .collect();
    if players < 3 || players + 1 > givens.len() {
        return Err(format!("--players must be between 3 and {}", givens.len() - 1).into());
    }
    let mut rng = Rng::new(seed);
    rng.shuffle(&mut givens);
    let mut persons: Vec<Person> = givens
        .into_iter()
        .take(players + 1)
        .map(|given| {
            let surname = SURNAMES[rng.below(SURNAMES.len())];
            Person {
                name: format!("{surname}{given}"),
                room: format!("{given}の部屋"),
                given,
                intro: String::new(),
                first_person: FIRST_PERSONS[rng.below(FIRST_PERSONS.len())],
                power: 0,
            }
        })
        .collect();
    let victim = 0;
    let murderer = 1 + rng.below(players);
    let all_players: Vec<usize> = (1..=players).collect();
    let innocents: Vec<usize> = all_players.iter().copied().filter(|p| *p != murderer).collect();
    let accomplice = (players >= 5).then(|| *innocents.last().unwrap());
    let honest: Vec<usize> = innocents
        .iter()
        .copied()
        .filter(|person| Some(*person) != accomplice)
        .collect();
    let v = persons[victim].name.clone();
    let m = persons[murderer].name.clone();
    let victim_room = persons[victim].room.clone();
    persons[victim].intro = "館の主人。事件の被害者".to_string();
    for &p in &all_players {
        persons[p].intro = format!("{v}に招かれた客");
    }

    let activity_count = (2 + players / 8).min(ACTIVITY_ROOMS.len());
    let mut activity: Vec<String> = vec![STUDY.to_string()];
    activity.extend(ACTIVITY_ROOMS[..activity_count].iter().map(|s| s.to_string()));
    let mut places = Vec::new();
    let mut links = Vec::new();
    let place = |name: &str, floor: &str, outdoor: bool| Place {
        name: name.to_string(),
        floor: floor.to_string(),
        outdoor,
    };
    let link = |a: &str, b: &str, door: String, seconds: u32, dotted: bool| Link {
        a: a.to_string(),
        b: b.to_string(),
        door,
        seconds,
        dotted,
    };
    for name in [DINING.to_string(), KITCHEN.to_string()].into_iter().chain(activity.clone()) {
        places.push(place(&name, "1階", false));
        links.push(link(&name, HALL, format!("{name}の扉"), 5, false));
    }
    places.push(place(HALL, "1階", false));
    links.push(link(DINING, KITCHEN, "配膳口".to_string(), 3, false));
    places.push(place(GARDEN, "", true));
    links.push(link(HALL, GARDEN, "勝手口".to_string(), 70, false));
    links.push(link(GARDEN, KITCHEN, "窓".to_string(), 0, true));
    let floors = (players + 1).div_ceil(ROOMS_PER_FLOOR);
    for floor in 2..=floors + 1 {
        let corridor = format!("{floor}階の廊下");
        let below = if floor == 2 {
            HALL.to_string()
        } else {
            format!("{}階の廊下", floor - 1)
        };
        places.push(place(&corridor, &format!("{floor}階"), false));
        links.push(link(&below, &corridor, "階段".to_string(), 20, false));
    }
    for (index, person) in persons.iter().enumerate() {
        let floor = 2 + index / ROOMS_PER_FLOOR;
        places.push(place(&person.room, &format!("{floor}階"), false));
        links.push(link(
            &person.room,
            &format!("{floor}階の廊下"),
            format!("{}の扉", person.room),
            5,
            false,
        ));
    }

    let names = |members: &[usize], joiner: &str| {
        members
            .iter()
            .map(|p| persons[*p].name.clone())
            .collect::<Vec<_>>()
            .join(joiner)
    };
    let mut events = Vec::new();
    let event = |start: u32, end: u32, place: &str, text: String, who: Vec<usize>, action: &str| Event {
        start,
        end,
        place: place.to_string(),
        text,
        who,
        witnesses: Vec::new(),
        action: action.to_string(),
    };
    events.push(event(
        hm(18, 20),
        hm(18, 40),
        &victim_room,
        format!("{v}が書類に目を通す"),
        vec![victim],
        "書類に目を通す",
    ));
    for &p in &all_players {
        events.push(event(
            hm(18, 20),
            hm(18, 40),
            &persons[p].room,
            format!("{}が自室で荷物を解く", persons[p].name),
            vec![p],
            "荷物を解く",
        ));
    }
    let mut everyone = vec![victim];
    everyone.extend(&all_players);
    let mut dinner = event(hm(19, 0), hm(20, 0), DINING, "全員で夕食をとる".to_string(), everyone, "夕食をとる");
    for _ in 0..players.min(3) {
        let viewer = all_players[rng.below(players)];
        let others: Vec<usize> = all_players.iter().copied().filter(|p| *p != viewer).collect();
        let seen = others[rng.below(others.len())];
        let sentence = format!(
            "{}は、{DINING}から、{DINING}の{}を見た。",
            persons[viewer].name, persons[seen].name
        );
        if !dinner.witnesses.contains(&sentence) {
            dinner.witnesses.push(sentence);
        }
    }
    events.push(dinner);
    for (index, group) in make_groups(all_players.clone(), &mut rng).iter().enumerate() {
        let room = &activity[index % activity.len()];
        events.push(event(
            hm(20, 10),
            hm(20, 40),
            room,
            format!("{}が{room}で談笑する", names(group, "と")),
            group.clone(),
            "談笑する",
        ));
    }
    events.push(event(
        hm(20, 10),
        hm(20, 55),
        &victim_room,
        format!("{v}が自室で手紙を書く"),
        vec![victim],
        "手紙を書く",
    ));
    events.push(event(
        hm(20, 41),
        hm(20, 46),
        KITCHEN,
        format!("{m}が厨房で薬瓶を開ける"),
        vec![murderer],
        "薬瓶を開ける",
    ));
    let garden_witness = innocents[0];
    let mut garden = event(
        hm(20, 42),
        hm(20, 44),
        GARDEN,
        format!("{}が中庭を歩く", persons[garden_witness].name),
        vec![garden_witness],
        "中庭を歩く",
    );
    garden.witnesses.push(format!(
        "{}は、{GARDEN}から、{KITCHEN}の{m}を見た。",
        persons[garden_witness].name
    ));
    events.push(garden);
    events.push(event(
        hm(21, 0),
        hm(21, 10),
        &victim_room,
        format!("{m}が{v}の部屋を訪ねる"),
        vec![murderer, victim],
        "部屋を訪ねる",
    ));
    let alibi_groups = make_groups(innocents.clone(), &mut rng);
    for group in &alibi_groups {
        let room = persons[group[0]].room.clone();
        events.push(event(
            hm(20, 50),
            hm(21, 20),
            &room,
            format!("{}が{room}で話し込む", names(group, "と")),
            group.clone(),
            "話し込む",
        ));
    }
    events.push(event(
        hm(21, 40),
        hm(21, 40),
        &victim_room,
        format!("{v}が死亡する"),
        vec![victim],
        "",
    ));
    for &p in &innocents {
        events.push(event(
            hm(21, 30),
            hm(22, 0),
            &persons[p].room,
            format!("{}が自室で休む", persons[p].name),
            vec![p],
            "休む",
        ));
    }
    events.push(event(
        hm(21, 20),
        hm(21, 50),
        &persons[murderer].room,
        format!("{m}が自室で着替える"),
        vec![murderer],
        "着替える",
    ));
    events.push(event(
        hm(22, 10),
        hm(22, 30),
        &victim_room,
        format!("全員が{v}の部屋に集まる"),
        all_players.clone(),
        "遺体を見つける",
    ));
    events.sort_by_key(|e| e.start);

    let place_names: Vec<String> = places.iter().map(|p| p.name.clone()).collect();
    let d = distances(&place_names, &links);
    let at = |name: &str| place_names.iter().position(|p| p == name).unwrap();
    for person in 0..persons.len() {
        let own: Vec<&Event> = events.iter().filter(|e| e.who.contains(&person)).collect();
        for pair in own.windows(2) {
            let needed = d[at(&pair[0].place)][at(&pair[1].place)].ok_or("no route")?;
            if pair[1].start <= pair[0].end || needed > (pair[1].start - pair[0].end) * 60 {
                return Err(format!("internal: schedule of {} is infeasible", persons[person].name).into());
            }
        }
    }

    let mut cards = Vec::new();
    let card = |name: String, place: &str, body: String, shows: Vec<String>| Card {
        name,
        place: place.to_string(),
        body,
        shows,
        forger: String::new(),
        exposer: String::new(),
        gate: String::new(),
        drawers: String::new(),
        disclosure: String::new(),
        power: 0,
    };
    let vg = persons[victim].given.clone();
    let bottle = "開いた薬瓶".to_string();
    let memo = format!("{vg}のメモ");
    let diary_of_victim = format!("{vg}の手帳");
    cards.push(card(
        bottle.clone(),
        KITCHEN,
        "流しの陰に置かれていた薬瓶。栓が抜かれ中身が減っている。".to_string(),
        vec!["厨房で薬瓶が開けられた".to_string()],
    ));
    cards.push(card(
        memo.clone(),
        &victim_room,
        format!("{v}の字で「21時 客と話す」と書かれたメモ。"),
        vec![format!("{v}は21時に客と会う約束をしていた")],
    ));
    let mut will = card(
        "遺書".to_string(),
        &victim_room,
        format!("「もう疲れた。{v}」とだけ書かれた便箋。"),
        vec![format!("{v}は自ら命を絶った")],
    );
    will.forger = m.clone();
    will.exposer = diary_of_victim.clone();
    cards.push(will);
    cards.push(card(
        diary_of_victim.clone(),
        STUDY,
        format!("{v}の手帳。署名はどの頁でも独特に崩して書かれている。"),
        vec![format!("{v}は署名を独特に崩して書く")],
    ));

    let mut secrets = Vec::new();
    for (index, &p) in all_players.iter().enumerate() {
        let text = PERSONAL_SECRETS[index % PERSONAL_SECRETS.len()]
            .replace("{A}", &persons[p].name)
            .replace("{V}", &v);
        let name = format!("{}の日記", persons[p].given);
        cards.push(card(
            name.clone(),
            &persons[p].room,
            format!("{}の日記。人に見せられないことが書かれている。", persons[p].name),
            vec![text.clone()],
        ));
        secrets.push(Secret {
            text,
            knowers: vec![p],
            card: name,
        });
    }
    let facts = [
        (format!("{m}は20時43分ごろ厨房で薬瓶を開けていた"), bottle.clone()),
        (format!("{m}は21時ごろ{victim_room}で{v}と言い争っていた"), memo.clone()),
        (format!("{m}は{v}に横領の証拠を握られていた"), String::new()),
        (format!("{m}の袖から薬品のにおいがした"), String::new()),
    ];
    let mut murderer_grounds = Vec::new();
    for (index, (text, card_name)) in facts.into_iter().enumerate() {
        murderer_grounds.push(text.clone());
        secrets.push(Secret {
            text,
            knowers: vec![honest[index % honest.len()]],
            card: card_name,
        });
    }
    let mut deductions = vec![Deduction {
        conclusion: format!("犯人は{m}である"),
        grounds: murderer_grounds,
        breaker: String::new(),
    }];
    for (index, &accused) in innocents.iter().enumerate() {
        if index % 3 != 0 {
            continue;
        }
        let group = alibi_groups.iter().find(|g| g.contains(&accused)).unwrap();
        let partner = *group.iter().find(|p| **p != accused).unwrap();
        let room = persons[group[0]].room.clone();
        let a = persons[accused].name.clone();
        let g = persons[accused].given.clone();
        let vial = format!("{a}の部屋に空の小瓶があった");
        let grudge = format!("{a}は{v}を恨んでいた");
        cards.push(card(
            format!("{g}の小瓶"),
            &persons[accused].room,
            "棚の奥にあった空の小瓶。薬品のにおいが残っている。".to_string(),
            vec![vial.clone()],
        ));
        cards.push(card(
            format!("{g}宛ての手紙"),
            STUDY,
            format!("{v}が{a}に宛てた書きかけの手紙。厳しい言葉が並ぶ。"),
            vec![grudge.clone()],
        ));
        let breaker = format!("{a}は21時に{}と{room}にいた", persons[partner].name);
        secrets.push(Secret {
            text: breaker.clone(),
            knowers: vec![accused, partner],
            card: String::new(),
        });
        deductions.push(Deduction {
            conclusion: format!("犯人は{a}である"),
            grounds: vec![vial, grudge],
            breaker,
        });
    }
    let filler_places: Vec<String> = places
        .iter()
        .filter(|p| !p.name.ends_with("の廊下"))
        .map(|p| p.name.clone())
        .collect();
    let filler_start = cards.len();
    let fillers = (4 * players).saturating_sub(cards.len()).max(3);
    for index in 0..fillers {
        let object = FILLER_OBJECTS[index % FILLER_OBJECTS.len()];
        let name = match index / FILLER_OBJECTS.len() {
            0 => object.to_string(),
            round => format!("{object}その{}", round + 1),
        };
        let at = filler_places[rng.below(filler_places.len())].clone();
        cards.push(card(
            name.clone(),
            &at,
            format!("{at}で見つかった{object}。事件とのかかわりは分からない。"),
            vec![format!("{name}が{at}にあった")],
        ));
    }
    cards[filler_start].disclosure = "必ず公開".to_string();
    cards[filler_start + 1].gate = format!("カード「{}」の公開後", cards[filler_start].name);
    cards[filler_start + 1].drawers = format!("{} 以外", persons[murderer].name);
    cards[filler_start + 2].gate = "2 回目の調査から".to_string();
    cards[filler_start + 2].disclosure = "公開できない".to_string();
    cards[filler_start + 2].place = persons[honest[0]].name.clone();
    if cards.len() > 4 * players {
        return Err("internal: too many cards".into());
    }
    for (i, a) in cards.iter().enumerate() {
        if cards[i + 1..].iter().any(|b| b.name == a.name) {
            return Err(format!("internal: duplicate card {}", a.name).into());
        }
    }
    for (i, a) in secrets.iter().enumerate() {
        for (j, b) in secrets.iter().enumerate() {
            if i != j && b.text.contains(&a.text) {
                return Err(format!("internal: secret {} is ambiguous", a.text).into());
            }
        }
    }

    let mut goals = Vec::new();
    for (index, &p) in all_players.iter().enumerate() {
        if p == murderer {
            goals.push(Goal {
                person: p,
                goal: "犯人だと見破られない".to_string(),
                points: 8,
                condition: format!("投票で{m}が犯人に指名されない"),
            });
        } else {
            goals.push(Goal {
                person: p,
                goal: "犯人を当てる".to_string(),
                points: 5,
                condition: "投票で犯人を指名する".to_string(),
            });
        }
        let (goal, condition) = match index % 4 {
            0 => (
                format!("{}を手に入れる", cards[filler_start].name),
                format!("カード「{}」を手に入れる", cards[filler_start].name),
            ),
            1 => (
                format!("{}を知られない", secrets[index].text),
                format!("「{}」が公開されない", secrets[index].text),
            ),
            2 => (
                format!("{}を公開する", cards[filler_start].shows[0]),
                format!("「{}」が公開される", cards[filler_start].shows[0]),
            ),
            _ => {
                let target = all_players[(index + 1) % all_players.len()];
                (
                    format!("{}に秘密を伝える", persons[target].name),
                    format!("密談で{}に「{}」を伝える", persons[target].name, secrets[index].text),
                )
            }
        };
        goals.push(Goal {
            person: p,
            goal,
            points: 2,
            condition,
        });
    }
    if players == 3 {
        let owner = all_players[0];
        let target = all_players[1];
        goals.push(Goal {
            person: owner,
            goal: format!("{}に秘密を伝える", persons[target].name),
            points: 2,
            condition: format!(
                "密談で{}に「{}」を伝える",
                persons[target].name, secrets[0].text
            ),
        });
    }

    for (index, person) in persons.iter_mut().enumerate().skip(1) {
        person.power = 1 + (index % 2) as u32;
    }
    let holder = *honest.last().unwrap();
    let holder_name = persons[holder].name.clone();
    secrets.push(Secret {
        text: format!("{ROLE}は{holder_name}である"),
        knowers: vec![holder],
        card: memo.clone(),
    });
    for (name, power) in [(&diary_of_victim, 2), (&bottle, 1)] {
        let power_card = cards
            .iter_mut()
            .find(|card| &card.name == name)
            .ok_or("internal: no power card")?;
        power_card.power = power;
    }
    let contenders: Vec<usize> = all_players.iter().copied().filter(|p| *p != holder).collect();
    let action = match rng.below(3) {
        0 => Action {
            name: "遺言書の確保".to_string(),
            actors: "全員".to_string(),
            target: ROLE.to_string(),
            condition: "対象よりパワーが高い".to_string(),
        },
        1 => Action {
            name: "金庫の解錠".to_string(),
            actors: "犯人".to_string(),
            target: holder_name.clone(),
            condition: "パワーが 3 以上".to_string(),
        },
        _ => Action {
            name: "執行人の指名".to_string(),
            actors: contenders
                .iter()
                .take(2)
                .map(|p| persons[*p].name.clone())
                .collect::<Vec<_>>()
                .join("、"),
            target: ROLE.to_string(),
            condition: "対象を正しく選ぶ".to_string(),
        },
    };
    goals.push(Goal {
        person: contenders[0],
        goal: format!("{}を成功させる", action.name),
        points: 2,
        condition: format!("アクション「{}」が成功する", action.name),
    });

    Ok(Scenario {
        persons,
        murderer,
        accomplice,
        places,
        links,
        events,
        cards,
        secrets,
        deductions,
        goals,
        action,
    })
}

fn render_persons(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .persons
        .iter()
        .enumerate()
        .map(|(index, p)| {
            let role = match index {
                0 => "被害者",
                i if i == s.murderer => "プレイヤー、犯人",
                i if Some(i) == s.accomplice => "プレイヤー、共犯者",
                _ => "プレイヤー",
            };
            vec![
                p.name.clone(),
                p.given.clone(),
                role.to_string(),
                p.intro.clone(),
                if index == 0 { String::new() } else { p.first_person.to_string() },
                p.room.clone(),
                if index == 0 { String::new() } else { p.power.to_string() },
            ]
        })
        .collect();
    format!(
        "# 登場人物\n\n{}",
        table(&["名前", "別名", "役割", "紹介", "一人称", "自室", "パワー"], &rows)
    )
}

fn render_places(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .places
        .iter()
        .map(|p| {
            vec![
                p.name.clone(),
                String::new(),
                p.floor.clone(),
                if p.outdoor { "はい" } else { "いいえ" }.to_string(),
            ]
        })
        .collect();
    let mut out = format!(
        "# 場所\n\n## 場所の一覧\n\n{}\n## つながり\n\n部屋を点、扉を線で書く。線のラベルは「扉の名前 通るのにかかる秒数」。点線は、通れないが見える線(窓など)。\n\n```mermaid\nflowchart LR\n",
        table(&["名前", "別名", "階", "屋外か"], &rows)
    );
    for link in &s.links {
        if link.dotted {
            out.push_str(&format!("  {} -.-|{}| {}\n", link.a, link.door, link.b));
        } else {
            out.push_str(&format!("  {} ---|{} {}秒| {}\n", link.a, link.door, link.seconds, link.b));
        }
    }
    out.push_str("```\n");
    out
}

fn render_timeline(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .events
        .iter()
        .map(|e| {
            vec![
                timeline_time(e.start, e.end),
                e.place.clone(),
                e.text.clone(),
                e.who.iter().map(|p| s.persons[*p].name.clone()).collect::<Vec<_>>().join("、"),
                e.witnesses.join(""),
            ]
        })
        .collect();
    format!(
        "---\ndefault_day: {DAY}\n---\n# 行動表\n\n事件の夜に実際に起きたことを、出来事ごとに 1 行で書く。\n\n{}",
        table(&["時刻", "場所", "出来事", "いた人", "目撃"], &rows)
    )
}

fn render_cards(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .cards
        .iter()
        .map(|c| {
            vec![
                c.name.clone(),
                c.place.clone(),
                c.body.clone(),
                c.shows.join("、"),
                c.forger.clone(),
                c.exposer.clone(),
                c.gate.clone(),
                c.drawers.clone(),
                c.disclosure.clone(),
                if c.power == 0 { String::new() } else { format!("+{}", c.power) },
            ]
        })
        .collect();
    format!(
        "# カード\n\n{}",
        table(
            &[
                "名前",
                "見つかる場所",
                "本文",
                "示すこと",
                "偽造した人",
                "見破るカード",
                "出る条件",
                "引ける人",
                "公開",
                "パワー",
            ],
            &rows,
        )
    )
}

fn render_secrets(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .secrets
        .iter()
        .map(|secret| {
            vec![
                secret.text.clone(),
                secret
                    .knowers
                    .iter()
                    .map(|p| s.persons[*p].name.clone())
                    .collect::<Vec<_>>()
                    .join("、"),
                secret.card.clone(),
            ]
        })
        .collect();
    format!("# 秘密\n\n{}", table(&["秘密", "知っている人", "明かされるカード"], &rows))
}

fn render_goals(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .goals
        .iter()
        .map(|g| {
            vec![
                s.persons[g.person].name.clone(),
                g.goal.clone(),
                g.points.to_string(),
                g.condition.clone(),
            ]
        })
        .collect();
    format!("# 目標\n\n{}", table(&["人物", "目標", "点数", "条件"], &rows))
}

fn render_rules(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = [
        ("プレイヤーの人数", format!("{} 人", s.persons.len() - 1)),
        ("被害者", s.persons[0].name.clone()),
        ("犯人", s.persons[s.murderer].name.clone()),
        (
            "共犯者",
            s.accomplice
                .map(|person| s.persons[person].name.clone())
                .unwrap_or_else(|| "なし".to_string()),
        ),
        (
            "嘘をつける人",
            if s.accomplice.is_some() {
                "犯人と共犯者".to_string()
            } else {
                "犯人だけ".to_string()
            },
        ),
        (
            "進行",
            "調査(2 トークン)→ 議論 10 分 → 調査(2 トークン)→ 密談 5 分 → 議論 15 分 → 投票 → アクション".to_string(),
        ),
        ("人の持ち物を調べる", "できる".to_string()),
        ("カードを隠す", "できる".to_string()),
        ("密談", "できる".to_string()),
        ("カードを渡す", "できる".to_string()),
    ]
    .into_iter()
    .map(|(key, value)| vec![key.to_string(), value])
    .collect();
    format!("# ルール\n\n{}", table(&["項目", "値"], &rows))
}

fn render_deductions(s: &Scenario) -> String {
    let rows: Vec<Vec<String>> = s
        .deductions
        .iter()
        .map(|d| vec![d.conclusion.clone(), d.grounds.join("、"), d.breaker.clone()])
        .collect();
    format!("# 推理\n\n{}", table(&["結論", "根拠", "崩す事実"], &rows))
}

fn render_intro(s: &Scenario) -> String {
    let v = &s.persons[0].name;
    format!(
        "---\naudience: all\nat: start\n---\n# 嵐の館の夜\n\n館の主人である{v}が招いた客は {} 人だった。\n\n夕食のあと、{v}は遺体となって見つかった。外は嵐で、誰も助けを呼べない。\n\n客たちは、互いの話を聞いて真相を確かめることにした。\n",
        s.persons.len() - 1
    )
}

fn render_actions(s: &Scenario) -> String {
    let action = &s.action;
    format!(
        "# アクション\n\n{}",
        table(
            &["名前", "できる人", "対象", "成功の条件"],
            &[vec![
                action.name.clone(),
                action.actors.clone(),
                action.target.clone(),
                action.condition.clone(),
            ]],
        )
    )
}

fn render_ending(s: &Scenario, caught: bool, succeeded: bool) -> String {
    let murderer = &s.persons[s.murderer].name;
    let action = &s.action.name;
    let (vote_when, vote_title, vote_result) = if caught {
        ("犯人が指名された", "指名", format!("投票の結果、{murderer}が犯人として指名された。"))
    } else {
        ("犯人が逃げ切った", "逃亡", "投票はまとまらず、犯人は嵐の闇へ消えた。".to_string())
    };
    let (action_when, action_title, action_result) = if succeeded {
        ("成功した", "成功", format!("そして、アクション「{action}」は成功した。"))
    } else {
        ("失敗した", "失敗", format!("そして、アクション「{action}」は失敗した。"))
    };
    format!(
        "---\naudience: all\nat: end\nwhen: {vote_when}、アクション「{action}」が{action_when}\n---\n# {vote_title}と{action_title}の結末\n\n{vote_result}{action_result}\n"
    )
}

fn render_handout(s: &Scenario, p: usize, rng: &mut Rng) -> Result<String, Box<dyn Error>> {
    let person = &s.persons[p];
    let v = &s.persons[0].name;
    let mut out = format!(
        "---\ncharacter: {}\nat: start\n---\n# あなたは{}です\n\n",
        person.name, person.name
    );
    out.push_str(&format!("あなたは{v}に招かれた客の一人だ。{v}とは長い付き合いがある。"));
    if p == s.murderer {
        out.push_str(&format!("そして、あなたは{v}を殺した。"));
    } else if Some(p) == s.accomplice {
        out.push_str(&format!("そして、あなたは犯人である{}に協力している。", s.persons[s.murderer].name));
    }
    out.push_str("\n\n## あなたの秘密\n\n");
    let known: Vec<&Secret> = s.secrets.iter().filter(|x| x.knowers.contains(&p)).collect();
    let mut definitions = Vec::new();
    for (index, secret) in known.iter().enumerate() {
        let label = format!("秘{}", index + 1);
        if index == 0 {
            out.push_str(&format!(
                "あなたには、人に知られたくない秘密がある。「{}」ということだ[^{label}]。\n\n",
                secret.text
            ));
        } else {
            out.push_str(&format!("あなたは、「{}」ことを知っている[^{label}]。\n\n", secret.text));
        }
        definitions.push(format!("[^{label}]: この文は、「{}」を伝えている。", secret.text));
    }
    out.push_str(&definitions.join("\n"));
    out.push_str("\n\n## 事件の夜\n\n");
    let own: Vec<&Event> = s.events.iter().filter(|e| e.who.contains(&p)).collect();
    let mut rows = Vec::new();
    for e in &own {
        let companions: Vec<String> = e
            .who
            .iter()
            .filter(|w| **w != p)
            .map(|w| s.persons[*w].given.clone())
            .collect();
        let mut cells = vec![span(e.start, e.end), e.place.clone(), e.action.clone(), companions.join("、")];
        if row_width(&cells) > MAX_TABLE_WIDTH {
            cells[3] = String::new();
        }
        if row_width(&cells) > MAX_TABLE_WIDTH {
            return Err(format!("internal: handout row too wide for {}", person.name).into());
        }
        rows.push(cells);
    }
    out.push_str(&table(&["時刻", "場所", "したこと", "一緒にいた人"], &rows));
    for e in &own {
        out.push_str(&format!(
            "\n{}、{}で過ごした。{}\n",
            prose_time(e.start),
            e.place,
            SCENES[rng.below(SCENES.len())]
        ));
    }
    out.push_str("\n## あなたの目的\n\n");
    for goal in s.goals.iter().filter(|g| g.person == p) {
        out.push_str(&format!("- {}。({} 点)\n", goal.goal, goal.points));
    }
    Ok(out)
}

pub fn generate(options: &Options) -> Result<(), Box<dyn Error>> {
    let s = build(options.players, options.seed)?;
    let mut rng = Rng::new(options.seed.wrapping_add(1));
    let out = &options.out;
    fs::create_dir_all(out)?;
    for dir in ["handouts", "texts"] {
        if out.join(dir).exists() {
            fs::remove_dir_all(out.join(dir))?;
        }
        fs::create_dir_all(out.join(dir))?;
    }
    let files = [
        ("登場人物.md", render_persons(&s)),
        ("場所.md", render_places(&s)),
        ("行動表.md", render_timeline(&s)),
        ("カード.md", render_cards(&s)),
        ("秘密.md", render_secrets(&s)),
        ("目標.md", render_goals(&s)),
        ("ルール.md", render_rules(&s)),
        ("推理.md", render_deductions(&s)),
        (ACTION_FILE, render_actions(&s)),
        ("texts/導入.md", render_intro(&s)),
        ("texts/指名-成功の結末.md", render_ending(&s, true, true)),
        ("texts/指名-失敗の結末.md", render_ending(&s, true, false)),
        ("texts/逃亡-成功の結末.md", render_ending(&s, false, true)),
        ("texts/逃亡-失敗の結末.md", render_ending(&s, false, false)),
    ];
    for (name, text) in files {
        fs::write(out.join(name), text)?;
    }
    for p in 1..s.persons.len() {
        let text = render_handout(&s, p, &mut rng)?;
        fs::write(out.join("handouts").join(format!("{}.md", s.persons[p].name)), text)?;
    }
    Ok(())
}

struct Lines {
    path: PathBuf,
    lines: Vec<String>,
}

impl Lines {
    fn read(path: PathBuf) -> Result<Self, Box<dyn Error>> {
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self {
            path,
            lines: text.lines().map(|l| l.to_string()).collect(),
        })
    }

    fn write(&self) -> Result<(), Box<dyn Error>> {
        fs::write(&self.path, format!("{}\n", self.lines.join("\n")))?;
        Ok(())
    }

    fn data_rows(&self) -> Vec<usize> {
        let is_separator = |line: &str| {
            let c = cells(line);
            line.trim_start().starts_with('|')
                && !c.is_empty()
                && c.iter().all(|x| !x.is_empty() && x.chars().all(|ch| ch == '-' || ch == ':'))
        };
        let mut rows = Vec::new();
        let mut in_table = false;
        for (index, line) in self.lines.iter().enumerate() {
            if !line.trim_start().starts_with('|') {
                in_table = false;
                continue;
            }
            if is_separator(line) {
                in_table = true;
                continue;
            }
            if in_table {
                rows.push(index);
            }
        }
        rows
    }

    fn header(&self, row: usize) -> Vec<String> {
        let mut index = row;
        while index > 0 && self.lines[index].trim_start().starts_with('|') {
            index -= 1;
        }
        cells(&self.lines[index + 1])
    }

    fn column(&self, row: usize, name: &str) -> Result<usize, Box<dyn Error>> {
        self.header(row)
            .iter()
            .position(|h| h == name)
            .ok_or_else(|| format!("{}: no column {name}", self.path.display()).into())
    }

    fn set_cell(&mut self, row: usize, column: usize, value: &str) {
        let mut c = cells(&self.lines[row]);
        c[column] = value.to_string();
        self.lines[row] = row_text(&c);
    }
}

fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|').map(|c| c.trim().to_string()).collect()
}

fn split_names(cell: &str) -> Vec<String> {
    cell.split('、').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

fn parse_clock(text: &str) -> Result<u32, Box<dyn Error>> {
    let (h, m) = text.trim().split_once(':').ok_or("bad time")?;
    Ok(h.parse::<u32>()? * 60 + m.parse::<u32>()?)
}

fn parse_span(cell: &str) -> Result<(u32, u32), Box<dyn Error>> {
    let body = cell.trim().strip_prefix(DAY).unwrap_or(cell).trim();
    match body.split_once('〜') {
        Some((a, b)) => Ok((parse_clock(a)?, parse_clock(b)?)),
        None => {
            let t = parse_clock(body)?;
            Ok((t, t))
        }
    }
}

struct Row {
    line: usize,
    start: u32,
    end: u32,
    place: String,
    text: String,
    who: Vec<String>,
}

struct Sight {
    row: usize,
    viewer: String,
    from: String,
    seen_place: String,
    seen: String,
}

struct World {
    dir: PathBuf,
    persons: Vec<(String, String)>,
    names: Vec<String>,
    links: Vec<(Link, usize)>,
    d: Vec<Vec<Option<u32>>>,
    places_file: Lines,
    timeline: Lines,
    rows: Vec<Row>,
    timeline_columns: [usize; 5],
}

impl World {
    fn load(dir: &Path) -> Result<Self, Box<dyn Error>> {
        let persons_file = Lines::read(dir.join("登場人物.md"))?;
        let mut persons = Vec::new();
        for row in persons_file.data_rows() {
            let c = cells(&persons_file.lines[row]);
            let role = persons_file.column(row, "役割")?;
            persons.push((c[0].clone(), c[role].clone()));
        }
        let places_file = Lines::read(dir.join("場所.md"))?;
        let names: Vec<String> = places_file
            .data_rows()
            .iter()
            .map(|row| cells(&places_file.lines[*row])[0].clone())
            .collect();
        let mut links = Vec::new();
        for (index, line) in places_file.lines.iter().enumerate() {
            let (operator, dotted) = if line.contains(" -.-|") {
                (" -.-|", true)
            } else if line.contains(" ---|") {
                (" ---|", false)
            } else {
                continue;
            };
            let Some((left, rest)) = line.split_once(operator) else { continue };
            let Some((label, right)) = rest.split_once('|') else { continue };
            let seconds = label
                .split_whitespace()
                .last()
                .and_then(|w| w.strip_suffix('秒'))
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            links.push((
                Link {
                    a: left.trim().to_string(),
                    b: right.trim().to_string(),
                    door: label.to_string(),
                    seconds,
                    dotted,
                },
                index,
            ));
        }
        let plain: Vec<Link> = links
            .iter()
            .map(|(l, _)| Link {
                a: l.a.clone(),
                b: l.b.clone(),
                door: l.door.clone(),
                seconds: l.seconds,
                dotted: l.dotted,
            })
            .collect();
        let d = distances(&names, &plain);
        let timeline = Lines::read(dir.join("行動表.md"))?;
        let data = timeline.data_rows();
        let first = *data.first().ok_or("行動表.md has no rows")?;
        let timeline_columns = [
            timeline.column(first, "時刻")?,
            timeline.column(first, "場所")?,
            timeline.column(first, "出来事")?,
            timeline.column(first, "いた人")?,
            timeline.column(first, "目撃")?,
        ];
        let mut rows = Vec::new();
        for line in data {
            let c = cells(&timeline.lines[line]);
            let (start, end) = parse_span(&c[timeline_columns[0]])?;
            rows.push(Row {
                line,
                start,
                end,
                place: c[timeline_columns[1]].clone(),
                text: c[timeline_columns[2]].clone(),
                who: split_names(&c[timeline_columns[3]]),
            });
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            persons,
            names,
            links,
            d,
            places_file,
            timeline,
            rows,
            timeline_columns,
        })
    }

    fn players(&self) -> Vec<String> {
        self.persons
            .iter()
            .filter(|(_, role)| role.contains("プレイヤー"))
            .map(|(name, _)| name.clone())
            .collect()
    }

    fn dist(&self, a: &str, b: &str) -> Option<u32> {
        let i = self.names.iter().position(|n| n == a)?;
        let j = self.names.iter().position(|n| n == b)?;
        self.d[i][j]
    }

    fn in_sight(&self, a: &str, b: &str) -> bool {
        a == b
            || self
                .links
                .iter()
                .any(|(l, _)| (l.a == a && l.b == b) || (l.a == b && l.b == a))
    }

    fn present(&self, person: &str, place: &str, start: u32, end: u32) -> bool {
        self.rows.iter().any(|r| {
            r.who.iter().any(|w| w == person) && r.place == place && r.start <= end && start <= r.end
        })
    }

    fn own_rows(&self, person: &str) -> Vec<&Row> {
        let mut own: Vec<&Row> = self.rows.iter().filter(|r| r.who.iter().any(|w| w == person)).collect();
        own.sort_by_key(|r| (r.start, r.end, r.line));
        own
    }

    fn sights(&self) -> Vec<Sight> {
        let mut found = Vec::new();
        for row in &self.rows {
            let cell = &cells(&self.timeline.lines[row.line])[self.timeline_columns[4]];
            for sentence in cell.split('。').filter(|s| !s.trim().is_empty()) {
                let Some((viewer, rest)) = sentence.split_once("は、") else { continue };
                let Some((from, rest)) = rest.split_once("から、") else { continue };
                let Some(target) = rest.strip_suffix("を見た") else { continue };
                let Some(seen) = self
                    .persons
                    .iter()
                    .map(|(n, _)| n)
                    .find(|n| target.ends_with(&format!("の{n}")))
                else {
                    continue;
                };
                found.push(Sight {
                    row: row.line,
                    viewer: viewer.to_string(),
                    from: from.to_string(),
                    seen_place: target[..target.len() - seen.len() - "の".len()].to_string(),
                    seen: seen.clone(),
                });
            }
        }
        found
    }

    fn row_at(&self, line: usize) -> &Row {
        self.rows.iter().find(|r| r.line == line).unwrap()
    }

    fn set_witness(&mut self, sight: &Sight, from: &str, seen_place: &str) -> Result<(), Box<dyn Error>> {
        let column = self.timeline_columns[4];
        let old = format!("{}は、{}から、{}の{}を見た。", sight.viewer, sight.from, sight.seen_place, sight.seen);
        let new = format!("{}は、{from}から、{seen_place}の{}を見た。", sight.viewer, sight.seen);
        let cell = cells(&self.timeline.lines[sight.row])[column].replacen(&old, &new, 1);
        self.timeline.set_cell(sight.row, column, &cell);
        self.timeline.write()
    }

    fn append_row(&mut self, start: u32, place: &str, text: String, who: &str) -> Result<(), Box<dyn Error>> {
        let last = self.rows.iter().map(|r| r.line).max().unwrap();
        let mut c = vec![String::new(); 5];
        c[self.timeline_columns[0]] = timeline_time(start, start);
        c[self.timeline_columns[1]] = place.to_string();
        c[self.timeline_columns[2]] = text;
        c[self.timeline_columns[3]] = who.to_string();
        self.timeline.lines.insert(last + 1, row_text(&c));
        self.timeline.write()
    }

    fn handouts(&self) -> Result<Vec<PathBuf>, Box<dyn Error>> {
        let mut files: Vec<PathBuf> = fs::read_dir(self.dir.join("handouts"))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        Ok(files)
    }
}

fn inject_two_places(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for person in w.players() {
        let own = w.own_rows(&person);
        for (index, row) in own.iter().enumerate() {
            if row.end < row.start + 2 {
                continue;
            }
            let mid = row.start + (row.end - row.start) / 2;
            let next = own.get(index + 1);
            for place in &w.names {
                let reachable = match next {
                    Some(next) => w.dist(place, &next.place).is_some_and(|s| s <= (next.start - mid) * 60),
                    None => true,
                };
                if *place != row.place && reachable {
                    candidates.push((person.clone(), mid, place.clone()));
                }
            }
        }
    }
    let (person, mid, place) = rng.pick(&candidates)?.clone();
    w.append_row(mid, &place, format!("{person}が{place}をのぞく"), &person)
}

fn inject_travel_time(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for person in w.players() {
        let own = w.own_rows(&person);
        for (index, row) in own.iter().enumerate() {
            if row.start >= row.end {
                continue;
            }
            let next = own.get(index + 1);
            if next.is_some_and(|n| n.start <= row.end) {
                continue;
            }
            for place in &w.names {
                let far = w.dist(&row.place, place).is_some_and(|s| s > 59);
                let onward = match next {
                    Some(next) => *place != next.place
                        && w.dist(place, &next.place).is_some_and(|s| s <= (next.start - row.end) * 60),
                    None => true,
                };
                if *place != row.place && far && onward {
                    candidates.push((person.clone(), row.end, place.clone()));
                }
            }
        }
    }
    let (person, at, place) = rng.pick(&candidates)?.clone();
    w.append_row(at, &place, format!("{person}が{place}に立ち寄る"), &person)
}

fn inject_dead_person(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let death = w.rows.iter().find(|r| r.text.contains("死亡する")).ok_or("no death row")?;
    let (dead, at, place) = (death.who[0].clone(), death.start, death.place.clone());
    let candidates: Vec<usize> = w
        .rows
        .iter()
        .filter(|r| r.start > at && r.place == place && !r.who.contains(&dead))
        .map(|r| r.line)
        .collect();
    let line = *rng.pick(&candidates)?;
    let column = w.timeline_columns[3];
    let mut who = w.row_at(line).who.clone();
    who.push(dead);
    w.timeline.set_cell(line, column, &who.join("、"));
    w.timeline.write()
}

fn inject_witness_not_there(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for (index, sight) in w.sights().into_iter().enumerate() {
        let row = w.row_at(sight.row);
        for place in &w.names {
            if *place != sight.from
                && w.in_sight(place, &sight.seen_place)
                && !w.present(&sight.viewer, place, row.start, row.end)
            {
                candidates.push((index, place.clone()));
            }
        }
    }
    let (index, place) = rng.pick(&candidates)?.clone();
    let sight = w.sights().into_iter().nth(index).unwrap();
    let seen_place = sight.seen_place.clone();
    w.set_witness(&sight, &place, &seen_place)
}

fn inject_witness_nothing_to_see(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for (index, sight) in w.sights().into_iter().enumerate() {
        let row = w.row_at(sight.row);
        for place in &w.names {
            if *place != sight.seen_place
                && w.in_sight(&sight.from, place)
                && !w.present(&sight.seen, place, row.start, row.end)
            {
                candidates.push((index, place.clone()));
            }
        }
    }
    let (index, place) = rng.pick(&candidates)?.clone();
    let sight = w.sights().into_iter().nth(index).unwrap();
    let from = sight.from.clone();
    w.set_witness(&sight, &from, &place)
}

fn inject_witness_no_sight(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for sight in w.sights() {
        let joins = |l: &Link| {
            (l.a == sight.from && l.b == sight.seen_place) || (l.b == sight.from && l.a == sight.seen_place)
        };
        let solid = w.links.iter().any(|(l, _)| !l.dotted && joins(l));
        let dotted: Vec<usize> = w.links.iter().filter(|(l, _)| l.dotted && joins(l)).map(|(_, i)| *i).collect();
        if sight.from != sight.seen_place && !solid && !dotted.is_empty() {
            candidates.push(dotted);
        }
    }
    let mut lines = rng.pick(&candidates)?.clone();
    lines.sort();
    for line in lines.into_iter().rev() {
        w.places_file.lines.remove(line);
    }
    w.places_file.write()
}

fn inject_handout_table_mismatch(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut candidates = Vec::new();
    for path in w.handouts()? {
        let file = Lines::read(path.clone())?;
        for row in file.data_rows() {
            if file.header(row).first().is_some_and(|h| h == "時刻") {
                candidates.push((path.clone(), row));
            }
        }
    }
    let (path, row) = rng.pick(&candidates)?.clone();
    let mut file = Lines::read(path)?;
    let column = file.column(row, "場所")?;
    let current = cells(&file.lines[row])[column].clone();
    let others: Vec<&String> = w.names.iter().filter(|n| **n != current).collect();
    let place = rng.pick(&others)?.to_string();
    file.set_cell(row, column, &place);
    file.write()
}

fn inject_contradicts_timeline(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    const MARKER: &str = "で過ごした。";
    let mut candidates = Vec::new();
    for path in w.handouts()? {
        let file = Lines::read(path.clone())?;
        for (index, line) in file.lines.iter().enumerate() {
            if line.contains(MARKER) && line.contains('、') {
                candidates.push((path.clone(), index));
            }
        }
    }
    let (path, index) = rng.pick(&candidates)?.clone();
    let mut file = Lines::read(path)?;
    let line = file.lines[index].clone();
    let (time, rest) = line.split_once('、').unwrap();
    let (current, tail) = rest.split_once(MARKER).unwrap();
    let others: Vec<&String> = w
        .names
        .iter()
        .filter(|n| *n != current && !n.contains('の'))
        .collect();
    let place = rng.pick(&others)?.to_string();
    file.lines[index] = format!("{time}、{place}{MARKER}{tail}");
    file.write()
}

fn inject_knows_undeclared(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let secrets = Lines::read(w.dir.join("秘密.md"))?;
    let mut candidates = Vec::new();
    for row in secrets.data_rows() {
        let c = cells(&secrets.lines[row]);
        let knowers = split_names(&c[secrets.column(row, "知っている人")?]);
        let text = c[secrets.column(row, "秘密")?].clone();
        for reader in w.players() {
            if !knowers.contains(&reader) {
                candidates.push((text.clone(), reader));
            }
        }
    }
    let (text, reader) = rng.pick(&candidates)?.clone();
    let mut file = Lines::read(w.dir.join("handouts").join(format!("{reader}.md")))?;
    let section = file
        .lines
        .iter()
        .position(|l| l.trim() == "## あなたの秘密")
        .ok_or("no secret section")?;
    let next = (section + 1..file.lines.len())
        .find(|i| file.lines[*i].starts_with('#'))
        .unwrap_or(file.lines.len());
    let label = format!("秘{}", 100 + file.lines.iter().filter(|l| l.starts_with("[^")).count());
    let inserted = [
        format!("あなたは、「{text}」ことを知っている[^{label}]。"),
        String::new(),
        format!("[^{label}]: この文は、「{text}」を伝えている。"),
        String::new(),
    ];
    file.lines.splice(next..next, inserted);
    file.write()
}

fn inject_unknown_person(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(w.dir.join("目標.md"))?;
    let rows = file.data_rows();
    let row = *rng.pick(&rows)?;
    let column = file.column(row, "人物")?;
    file.set_cell(row, column, UNKNOWN_PERSON);
    file.write()
}

fn inject_unknown_place(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let secrets = Lines::read(w.dir.join("秘密.md"))?;
    let mut referenced = Vec::new();
    for row in secrets.data_rows() {
        referenced.extend(split_names(&cells(&secrets.lines[row])[secrets.column(row, "明かされるカード")?]));
    }
    let mut file = Lines::read(w.dir.join("カード.md"))?;
    for row in file.data_rows() {
        referenced.extend(split_names(&cells(&file.lines[row])[file.column(row, "見破るカード")?]));
    }
    let mut candidates = Vec::new();
    for row in file.data_rows() {
        let c = cells(&file.lines[row]);
        if !referenced.contains(&c[file.column(row, "名前")?]) && c[file.column(row, "偽造した人")?].is_empty() {
            candidates.push(row);
        }
    }
    let row = *rng.pick(&candidates)?;
    let column = file.column(row, "見つかる場所")?;
    file.set_cell(row, column, UNKNOWN_PLACE);
    file.write()
}

fn inject_unknown_card(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(w.dir.join("秘密.md"))?;
    let rows = file.data_rows();
    let row = *rng.pick(&rows)?;
    let column = file.column(row, "明かされるカード")?;
    file.set_cell(row, column, UNKNOWN_CARD);
    file.write()
}

fn inject_forgery_undetectable(w: &mut World, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(w.dir.join("カード.md"))?;
    let mut candidates = Vec::new();
    for row in file.data_rows() {
        if !cells(&file.lines[row])[file.column(row, "偽造した人")?].is_empty() {
            candidates.push(row);
        }
    }
    let row = *rng.pick(&candidates)?;
    let column = file.column(row, "見破るカード")?;
    file.set_cell(row, column, "");
    file.write()
}

fn set_rule(dir: &Path, key: &str, value: &str) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(dir.join("ルール.md"))?;
    let row = file
        .data_rows()
        .into_iter()
        .find(|row| cells(&file.lines[*row])[0] == key)
        .ok_or_else(|| format!("no rule `{key}`"))?;
    file.set_cell(row, 1, value);
    file.write()
}

fn inject_card_cell(dir: &Path, column: &str, value: &str) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(dir.join("カード.md"))?;
    let row = *file.data_rows().last().ok_or("no card")?;
    let column = file.column(row, column)?;
    file.set_cell(row, column, value);
    file.write()
}

fn replace_goal_conditions(dir: &Path, needle: &str, condition: &str) -> Result<(), Box<dyn Error>> {
    let mut goals = Lines::read(dir.join("目標.md"))?;
    for row in goals.data_rows() {
        let column = goals.column(row, "条件")?;
        if cells(&goals.lines[row])[column].contains(needle) {
            goals.set_cell(row, column, condition);
        }
    }
    goals.write()
}

fn inject_vote_not_decisive(w: &World) -> Result<(), Box<dyn Error>> {
    let rules = Lines::read(w.dir.join("ルール.md"))?;
    let culprit = rules
        .data_rows()
        .into_iter()
        .map(|row| cells(&rules.lines[row]))
        .find(|row| row[0] == "犯人")
        .ok_or("no culprit")?[1]
        .clone();
    let players: Vec<String> = w.players().into_iter().filter(|player| player != &culprit).collect();
    let count = w.players().len().div_ceil(2);
    let deductions = Lines::read(w.dir.join("推理.md"))?;
    let deduction = *deductions.data_rows().first().ok_or("no deduction")?;
    let grounds = split_names(&cells(&deductions.lines[deduction])[deductions.column(deduction, "根拠")?]);
    let breakers: Vec<String> = deductions
        .data_rows()
        .into_iter()
        .flat_map(|row| {
            split_names(&cells(&deductions.lines[row])[deductions.column(row, "崩す事実").unwrap()])
        })
        .collect();
    let mut cards = Lines::read(w.dir.join("カード.md"))?;
    let rows = cards.data_rows();
    for (row, ground) in rows.into_iter().zip(&grounds) {
        let shows = cards.column(row, "示すこと")?;
        let mut facts = split_names(&cells(&cards.lines[row])[shows]);
        facts.push(ground.clone());
        cards.set_cell(row, shows, &facts.join("、"));
        let disclosure = cards.column(row, "公開")?;
        cards.set_cell(row, disclosure, "必ず公開");
    }
    if let Some(row) = cards.data_rows().first().copied() {
        let shows = cards.column(row, "示すこと")?;
        let mut facts = split_names(&cells(&cards.lines[row])[shows]);
        facts.extend(breakers);
        cards.set_cell(row, shows, &facts.join("、"));
    }
    cards.write()?;
    set_rule(&w.dir, "共犯者", &players[..count].join("、"))
}

fn inject_unsolvable_if_kept(dir: &Path) -> Result<(), Box<dyn Error>> {
    let deductions = Lines::read(dir.join("推理.md"))?;
    let row = *deductions.data_rows().first().ok_or("no deduction")?;
    let grounds = split_names(&cells(&deductions.lines[row])[deductions.column(row, "根拠")?]);
    let secrets = Lines::read(dir.join("秘密.md"))?;
    let secret_row = secrets
        .data_rows()
        .into_iter()
        .find(|row| {
            let values = cells(&secrets.lines[*row]);
            grounds.contains(&values[secrets.column(*row, "秘密").unwrap()])
                && values[secrets.column(*row, "明かされるカード").unwrap()].is_empty()
        })
        .ok_or("no private deduction ground")?;
    let values = cells(&secrets.lines[secret_row]);
    let fact = values[secrets.column(secret_row, "秘密")?].clone();
    let owner = split_names(&values[secrets.column(secret_row, "知っている人")?])
        .first()
        .ok_or("no knower")?
        .clone();
    let mut goals = Lines::read(dir.join("目標.md"))?;
    let goal_row = goals
        .data_rows()
        .into_iter()
        .find(|row| cells(&goals.lines[*row])[goals.column(*row, "人物").unwrap()] == owner)
        .ok_or("no goal owner")?;
    let column = goals.column(goal_row, "条件")?;
    goals.set_cell(goal_row, column, &format!("「{fact}」が公開されない"));
    goals.write()
}

fn inject_action_cell(dir: &Path, column: &str, value: &str) -> Result<(), Box<dyn Error>> {
    let mut file = Lines::read(dir.join(ACTION_FILE))?;
    let row = *file.data_rows().first().ok_or("no action")?;
    let column = file.column(row, column)?;
    file.set_cell(row, column, value);
    file.write()
}

fn inject_action_target_unreachable(dir: &Path) -> Result<(), Box<dyn Error>> {
    inject_action_cell(dir, "対象", ROLE)?;
    inject_action_cell(dir, "成功の条件", "対象を正しく選ぶ")?;
    let mut secrets = Lines::read(dir.join("秘密.md"))?;
    let row = secrets
        .data_rows()
        .into_iter()
        .find(|row| cells(&secrets.lines[*row])[0].starts_with(&format!("{ROLE}は")))
        .ok_or("no role secret")?;
    let column = secrets.column(row, "明かされるカード")?;
    secrets.set_cell(row, column, "");
    secrets.write()
}

fn inject_ending_unreadable(dir: &Path) -> Result<(), Box<dyn Error>> {
    fs::copy(
        dir.join("texts/指名-成功の結末.md"),
        dir.join("texts/予備の指名-成功の結末.md"),
    )?;
    let mut file = Lines::read(dir.join("texts/指名-成功の結末.md"))?;
    let line = file
        .lines
        .iter()
        .position(|line| line.starts_with("when:"))
        .ok_or("no ending branch")?;
    file.lines[line] = "when: 全員が帰った".to_string();
    file.write()
}

fn inject_deduction(dir: &Path, code: &str, rng: &mut Rng) -> Result<(), Box<dyn Error>> {
    let rules = Lines::read(dir.join("ルール.md"))?;
    let culprit = rules
        .data_rows()
        .into_iter()
        .map(|row| cells(&rules.lines[row]))
        .find(|c| c[0] == "犯人")
        .ok_or("no culprit")?[1]
        .clone();
    let secrets = Lines::read(dir.join("秘密.md"))?;
    let secret_rows: Vec<Vec<String>> = secrets
        .data_rows()
        .into_iter()
        .map(|row| cells(&secrets.lines[row]))
        .collect();
    let cards = Lines::read(dir.join("カード.md"))?;
    let first_card = cards.data_rows().into_iter().next().ok_or("no card")?;
    let card_fact = split_names(&cells(&cards.lines[first_card])[cards.column(first_card, "示すこと")?])[0].clone();
    let mut file = Lines::read(dir.join("推理.md"))?;
    let rows = file.data_rows();
    let top = rows[0];
    let premises = split_names(&cells(&file.lines[top])[1]);
    let misleading: Vec<usize> = rows[1..]
        .iter()
        .copied()
        .filter(|row| !cells(&file.lines[*row])[2].is_empty())
        .collect();
    let personal = |owner: &str| -> Result<String, Box<dyn Error>> {
        secret_rows
            .iter()
            .find(|c| c[1] == owner && !c[2].is_empty() && !premises.contains(&c[0]))
            .map(|c| c[0].clone())
            .ok_or_else(|| format!("no personal secret of {owner}").into())
    };
    let first_knower = secret_rows
        .iter()
        .find(|c| c[0] == premises[0])
        .ok_or("the first premise is not in the secrets")?[1]
        .clone();
    let join = |facts: &[String]| facts.join("、");
    match code {
        "unsolvable" => {
            let wrong = cells(&file.lines[*rng.pick(&misleading)?])[0].clone();
            file.set_cell(top, 1, &join(&[premises[0].clone(), premises[1].clone(), wrong, premises[3].clone()]));
        }
        "unsolvable-if-hidden" => {
            let hidden = personal(&culprit)?;
            file.set_cell(top, 1, &join(&[premises[0].clone(), premises[1].clone(), hidden, premises[3].clone()]));
        }
        "misleading-stands" => file.set_cell(*rng.pick(&misleading)?, 2, &card_fact),
        "early-solve" => {
            let own = personal(&first_knower)?;
            file.set_cell(top, 1, &join(&[premises[0].clone(), premises[1].clone(), own]));
        }
        "solved-at-start" => file.set_cell(top, 1, &premises[0]),
        "unknown-fact" => {
            let mut changed = premises.clone();
            changed[0].push_str("らしい");
            file.set_cell(top, 1, &join(&changed));
        }
        "innocent-accused" => file.set_cell(*rng.pick(&misleading)?, 2, ""),
        other => return Err(format!("unknown fault `{other}`").into()),
    }
    file.write()
}

pub fn inject(dir: &Path, fault: &str, seed: u64) -> Result<&'static str, Box<dyn Error>> {
    let code = *FAULTS
        .iter()
        .find(|f| **f == fault)
        .ok_or_else(|| format!("unknown fault `{fault}`. see --list-faults"))?;
    let mut world = World::load(dir)?;
    let mut rng = Rng::new(seed ^ 0xF00D_FACE_CAFE_BEEF);
    match code {
        "two-places" => inject_two_places(&mut world, &mut rng)?,
        "travel-time" => inject_travel_time(&mut world, &mut rng)?,
        "dead-person" => inject_dead_person(&mut world, &mut rng)?,
        "witness-not-there" => inject_witness_not_there(&mut world, &mut rng)?,
        "witness-nothing-to-see" => inject_witness_nothing_to_see(&mut world, &mut rng)?,
        "witness-no-sight" => inject_witness_no_sight(&mut world, &mut rng)?,
        "handout-table-mismatch" => inject_handout_table_mismatch(&mut world, &mut rng)?,
        "contradicts-timeline" => inject_contradicts_timeline(&mut world, &mut rng)?,
        "knows-undeclared" => inject_knows_undeclared(&mut world, &mut rng)?,
        "unknown-person" => inject_unknown_person(&mut world, &mut rng)?,
        "unknown-place" => inject_unknown_place(&mut world, &mut rng)?,
        "unknown-card" => inject_unknown_card(&mut world, &mut rng)?,
        "forgery-undetectable" => inject_forgery_undetectable(&mut world, &mut rng)?,
        "goal-unachievable" => set_rule(dir, "カードを隠す", "できない")?,
        "card-may-remain" => set_rule(
            dir,
            "進行",
            "調査(1 トークン)→ 議論 10 分 → 調査(1 トークン)→ 議論 15 分 → 投票 → アクション",
        )?,
        "card-unreachable" => inject_card_cell(dir, "出る条件", "3 回目の調査から")?,
        "rules-conflict" => {
            set_rule(dir, "密談", "できない")?;
            replace_goal_conditions(dir, "密談で", "投票で犯人を指名する")?;
        }
        "unsolvable-if-kept" => inject_unsolvable_if_kept(dir)?,
        "unsolvable-without-trust" => set_rule(dir, "嘘をつける人", "全員")?,
        "vote-not-decisive" => inject_vote_not_decisive(&world)?,
        "ending-missing" => {
            fs::remove_file(dir.join("texts/逃亡-成功の結末.md"))?;
            fs::remove_file(dir.join("texts/逃亡-失敗の結末.md"))?;
        }
        "ending-missing-action" => fs::remove_file(dir.join("texts/指名-失敗の結末.md"))?,
        "ending-unreadable" => inject_ending_unreadable(dir)?,
        "card-condition-unreadable" => inject_card_cell(dir, "出る条件", "いつか")?,
        "action-decided" => inject_action_cell(dir, "成功の条件", "パワーが 99 以上")?,
        "action-unreadable" => inject_action_cell(dir, "成功の条件", "対象より強い")?,
        "action-target-unreachable" => inject_action_target_unreachable(dir)?,
        _ => inject_deduction(dir, code, &mut rng)?,
    }
    Ok(match code {
        "ending-missing-action" => "ending-missing",
        other => other,
    })
}

fn value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

pub fn run(args: &[String]) -> Result<(), Box<dyn Error>> {
    if args.iter().any(|a| a == "--list-faults") {
        for fault in FAULTS {
            println!("{fault}");
        }
        return Ok(());
    }
    let usage = "usage: extract gen --players N --seed S --out DIR [--fault KIND] | extract gen --list-faults";
    let options = Options {
        players: value(args, "--players").ok_or(usage)?.parse()?,
        seed: value(args, "--seed").ok_or(usage)?.parse()?,
        out: PathBuf::from(value(args, "--out").ok_or(usage)?),
    };
    generate(&options)?;
    if let Some(fault) = value(args, "--fault") {
        println!("{}", inject(&options.out, fault, options.seed)?);
    }
    Ok(())
}
