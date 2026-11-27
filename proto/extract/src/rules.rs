use crate::analyzer::{Analyzer, Tok, normalize_spaces};
use crate::entities::{Entities, Entity};
use crate::prose::{Handout, Sentence};
use serde::Serialize;
use std::error::Error;

const ARRIVE_VERBS: &[&str] = &[
    "行く",
    "来る",
    "戻る",
    "帰る",
    "入る",
    "向かう",
    "訪ねる",
    "訪れる",
    "訪問する",
    "運ぶ",
    "駆けつける",
    "着く",
    "到着する",
    "集まる",
    "上がる",
    "下りる",
    "降りる",
    "移る",
    "急ぐ",
    "走る",
    "通う",
    "出向く",
    "赴く",
];
const LEAVE_VERBS: &[&str] = &[
    "出る",
    "去る",
    "離れる",
    "立ち去る",
    "別れる",
    "出発する",
    "退出する",
    "発つ",
    "引き上げる",
];
const PASS_VERBS: &[&str] = &[
    "通る",
    "通り過ぎる",
    "通過する",
    "横切る",
    "渡る",
    "歩く",
    "上がる",
    "下りる",
    "降りる",
];
const STAY_VERBS: &[&str] = &[
    "過ごす",
    "泊まる",
    "滞在する",
    "残る",
    "待つ",
    "休む",
    "寝る",
    "眠る",
    "会う",
    "とる",
    "暮らす",
    "働く",
    "座る",
    "立つ",
    "住む",
];
const EXISTENTIAL_VERBS: &[&str] = &["いる", "居る"];
const MEETING_VERBS: &[&str] = &["訪ねる", "訪れる", "訪問する", "会う"];
const PLACE_OBJECT_VERBS: &[&str] = &["訪ねる", "訪れる", "訪問する"];
const NEAR_NOUNS: &[&str] = &[
    "前",
    "横",
    "隣",
    "そば",
    "脇",
    "近く",
    "外",
    "手前",
    "向かい",
    "傍",
];
const INSIDE_NOUNS: &[&str] = &["中", "奥", "内", "内部"];
const PERSON_SUFFIXES: &[&str] = &["さん", "さま", "様", "氏", "くん", "君", "ちゃん", "本人"];
const COARSE_WORDS: &[&str] = &[
    "夕方",
    "夕刻",
    "夕暮れ",
    "朝",
    "今朝",
    "昼",
    "晩",
    "昨晩",
    "夜",
    "今夜",
    "昨夜",
    "夜中",
    "深夜",
    "早朝",
    "明け方",
    "未明",
    "今日",
    "昨日",
    "明日",
    "明後日",
    "一昨日",
];
const APPROX_MARKERS: &[&str] = &["ごろ", "頃", "ころ", "すぎ", "過ぎ"];
const AFTER_MARKERS: &[&str] = &["すぎ", "過ぎ"];
const CASE_PARTICLES: &[&str] = &["で", "に", "へ", "を", "から", "まで"];
const SUBJECT_PARTICLES: &[&str] = &["が", "は", "も"];
const LIST_CONNECTORS: &[&str] = &["、", "・", "と", "や"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    Arrive,
    Stay,
    Leave,
    Pass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Read,
    Unreadable,
    OutOfScope,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Class::Read => "read",
            Class::Unreadable => "unreadable",
            Class::OutOfScope => "out_of_scope",
        }
    }
}

const DEATH_VERBS: &[&str] = &["死ぬ", "亡くなる", "息絶える", "死亡する", "絶命する", "死去する"];
const SEE_VERBS: &[&str] = &[
    "見る",
    "見かける",
    "見つける",
    "見える",
    "見下ろす",
    "見上げる",
    "眺める",
    "目撃する",
    "目にする",
];
const MINUTES_PER_DAY: u32 = 24 * 60;

pub struct Sighting {
    pub viewer: String,
    pub from: String,
    pub seen: Option<String>,
    pub seen_place: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TimeValue {
    Point(u32),
    From(u32),
    Until(u32),
    Range(u32, u32),
}

#[derive(Clone, Debug)]
pub struct TimeInfo {
    pub value: Option<TimeValue>,
    pub coarse: Option<String>,
    pub approx: bool,
    pub approx_after: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Record {
    pub file: String,
    pub line: usize,
    pub paragraph: usize,
    pub sentence: String,
    pub class: Class,
    pub who: Vec<String>,
    pub place: Option<String>,
    pub motion: Option<Motion>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub start_text: Option<String>,
    pub end_text: Option<String>,
    pub inherited: bool,
    pub coarse_time: Option<String>,
    pub time_approx: bool,
    pub missing: Vec<String>,
    pub notes: Vec<String>,
}

struct Pred {
    idx: usize,
    lemma: String,
    negated: bool,
    en_route: bool,
    away: bool,
}

struct PersonGroup {
    members: Vec<String>,
    particle: Option<String>,
    particle_idx: Option<usize>,
}

#[derive(PartialEq)]
enum Relation {
    Direct,
    Near,
    Modifier,
}

struct PlaceRef {
    place: String,
    surface: String,
    relation: Relation,
    particle: Option<String>,
    particle_idx: Option<usize>,
}

pub struct Chosen {
    pub place: String,
    pub motion: Motion,
    pred_idx: usize,
}

struct ClockSpan {
    first: usize,
    last: usize,
    value: TimeValue,
    approx: bool,
    after: bool,
}

pub struct Analysis {
    pub dialogue: bool,
    pub person_mentioned: bool,
    pub place_mentioned: bool,
    pub motion_verb_mentioned: bool,
    pub time: Option<TimeInfo>,
    pub several_clocks: bool,
    pub chosen: Option<Chosen>,
    pub who: Vec<String>,
    pub subjects: Vec<String>,
    pub companions: Vec<String>,
    pub notes: Vec<String>,
}

pub struct Extractor<'a> {
    pub analyzer: &'a Analyzer,
    pub entities: &'a Entities,
    pub default_day: u32,
}

pub fn format_minutes(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

pub fn format_day_span(start: u32, end: u32) -> String {
    if start == end {
        format_day_minutes(start)
    } else if start / MINUTES_PER_DAY == end / MINUTES_PER_DAY {
        format!(
            "{}〜{}:{:02}",
            format_day_minutes(start),
            (end % MINUTES_PER_DAY) / 60,
            end % 60
        )
    } else {
        format!("{}〜{}", format_day_minutes(start), format_day_minutes(end))
    }
}

pub fn format_day_minutes(minutes: u32) -> String {
    format!(
        "{}日目 {}:{:02}",
        minutes / MINUTES_PER_DAY + 1,
        (minutes % MINUTES_PER_DAY) / 60,
        minutes % 60
    )
}

pub fn prepare_text(text: &str) -> (String, bool) {
    let mut masked = String::new();
    let mut remainder = String::new();
    let mut depth = 0i32;
    for c in text.chars() {
        match c {
            '「' | '『' => {
                depth += 1;
                masked.push(c);
            }
            '」' | '』' => {
                depth = (depth - 1).max(0);
                masked.push(c);
            }
            _ if depth > 0 => {}
            _ => {
                masked.push(c);
                if !c.is_whitespace() && c != '。' {
                    remainder.push(c);
                }
            }
        }
    }
    let only_quotes = remainder
        .chars()
        .all(|c| matches!(c, '「' | '」' | '『' | '』'));
    (normalize_spaces(&masked), only_quotes)
}

impl<'a> Extractor<'a> {
    pub fn extract(&self, handout: &Handout) -> Result<Vec<Record>, Box<dyn Error>> {
        let mut records = Vec::new();
        let mut previous: Option<(usize, TimeInfo)> = None;
        for sentence in &handout.sentences {
            let analysis = self.analyze(&sentence.text, &handout.character)?;
            let inheritable = previous
                .as_ref()
                .filter(|(paragraph, _)| *paragraph == sentence.paragraph)
                .map(|(_, time)| time.clone());
            records.push(build_record(
                &handout.file,
                sentence,
                &analysis,
                inheritable,
            ));
            previous = analysis.time.clone().map(|time| (sentence.paragraph, time));
        }
        Ok(records)
    }

    pub fn analyze_sighting(&self, text: &str) -> Result<Sighting, Box<dyn Error>> {
        let (prepared, _) = prepare_text(text);
        let tokens = self.analyzer.tokenize(&prepared)?;
        let entity_of: Vec<Option<Entity>> = tokens
            .iter()
            .map(|t| self.entities.resolve(&t.surface, &t.pos, ""))
            .collect();
        let place_at = |i: usize| match entity_of.get(i) {
            Some(Some(Entity::Place(id))) => Some(id.clone()),
            _ => None,
        };
        let person_at = |i: usize| match entity_of.get(i) {
            Some(Some(Entity::Person(id))) => Some(id.clone()),
            _ => None,
        };
        let is = |i: usize, surface: &str| tokens.get(i).is_some_and(|t| t.is_surface(surface));
        let sees = find_preds(&tokens)
            .iter()
            .any(|p| !p.negated && SEE_VERBS.contains(&p.lemma.as_str()));
        let viewer = find_person_groups(&tokens, &entity_of, "")
            .into_iter()
            .find(|g| {
                g.particle
                    .as_deref()
                    .is_some_and(|p| SUBJECT_PARTICLES.contains(&p))
            })
            .and_then(|g| g.members.into_iter().next());
        let from_index = (0..tokens.len()).find(|&i| place_at(i).is_some() && is(i + 1, "から"));
        let mut target: Option<(String, Option<String>)> = None;
        for i in 0..tokens.len() {
            if Some(i) == from_index || target.is_some() {
                continue;
            }
            let Some(place) = place_at(i) else { continue };
            if is(i + 1, "の") {
                let follows_object = tokens[i + 2..]
                    .iter()
                    .take_while(|t| !t.is_surface("、"))
                    .any(|t| t.is_surface("を") || t.is_surface("が"));
                if follows_object {
                    target = Some((place, person_at(i + 2)));
                }
            } else if is(i + 1, "に") && tokens.get(i + 2).is_some_and(|t| t.base == "いる") {
                if let Some(person) = person_at(i + 3) {
                    target = Some((place, Some(person)));
                }
            } else if is(i + 1, "を") {
                target = Some((place, None));
            }
        }
        let mut missing = Vec::new();
        if viewer.is_none() {
            missing.push("見た人(登場人物の名前 + は/が)");
        }
        if from_index.is_none() {
            missing.push("どこから見たか(場所 + から)");
        }
        if target.is_none() {
            missing.push("何を見たか(「場所の人物を」「場所にいる人物を」「場所を」)");
        }
        if !sees {
            missing.push("見たことを表す動詞(見る・見かける・目撃する など)");
        }
        if !missing.is_empty() {
            return Err(format!("目撃の文から {} を読み取れない", missing.join(" と ")).into());
        }
        let (seen_place, seen) = target.unwrap();
        Ok(Sighting {
            viewer: viewer.unwrap(),
            from: place_at(from_index.unwrap()).unwrap(),
            seen,
            seen_place,
        })
    }

    pub fn tokens_of(&self, text: &str) -> Result<Vec<Tok>, Box<dyn Error>> {
        let (prepared, _) = prepare_text(text);
        self.analyzer.tokenize(&prepared)
    }

    pub fn analyze(&self, text: &str, viewpoint: &str) -> Result<Analysis, Box<dyn Error>> {
        let (prepared, only_quotes) = prepare_text(text);
        if only_quotes {
            return Ok(Analysis {
                dialogue: true,
                person_mentioned: false,
                place_mentioned: false,
                motion_verb_mentioned: false,
                time: None,
                several_clocks: false,
                chosen: None,
                who: Vec::new(),
                subjects: Vec::new(),
                companions: Vec::new(),
                notes: vec!["引用された台詞".to_string()],
            });
        }
        let tokens = self.analyzer.tokenize(&prepared)?;
        let entity_of: Vec<Option<Entity>> = tokens
            .iter()
            .map(|t| self.entities.resolve(&t.surface, &t.pos, viewpoint))
            .collect();
        let owner_room = self.entities.room_of(viewpoint).map(|r| r.to_string());
        let preds = find_preds(&tokens);
        let groups = find_person_groups(&tokens, &entity_of, viewpoint);
        let place_refs = find_place_refs(&tokens, &entity_of, owner_room.as_deref());
        let clock_spans = find_clock_spans(&tokens, self.default_day);
        let coarse = find_coarse(&tokens);

        let mut notes = Vec::new();
        let chosen = choose_place(&place_refs, &preds, &mut notes);

        let reference_idx = chosen.as_ref().map(|c| c.pred_idx);
        let selected_clock = select_clock(&clock_spans, reference_idx);
        let mut clock_values: Vec<TimeValue> = Vec::new();
        for span in &clock_spans {
            if !clock_values.contains(&span.value) {
                clock_values.push(span.value);
            }
        }
        let several_clocks =
            clock_values.len() > 1 && clock_values.iter().any(|value| matches!(value, TimeValue::Point(_)));
        let time = if selected_clock.is_some() || coarse.is_some() {
            Some(TimeInfo {
                value: selected_clock.as_ref().map(|s| s.value),
                coarse: if selected_clock.is_none() {
                    coarse
                } else {
                    None
                },
                approx: selected_clock.as_ref().is_some_and(|s| s.approx),
                approx_after: selected_clock.as_ref().is_some_and(|s| s.after),
            })
        } else {
            None
        };

        let (subjects, companions) = who_for(&groups, &preds, reference_idx);
        let who = if subjects.is_empty() {
            vec![viewpoint.to_string()]
        } else {
            subjects.clone()
        };
        let who = dedupe(who.into_iter().chain(companions.clone()).collect());

        let motion_verb_mentioned = preds.iter().any(|p| is_motion_lemma(&p.lemma));
        Ok(Analysis {
            dialogue: false,
            person_mentioned: entity_of
                .iter()
                .any(|e| matches!(e, Some(Entity::Person(_)) | Some(Entity::Speaker))),
            place_mentioned: entity_of
                .iter()
                .any(|e| matches!(e, Some(Entity::Place(_)) | Some(Entity::OwnRoom))),
            motion_verb_mentioned,
            time,
            several_clocks,
            chosen,
            who,
            subjects,
            companions,
            notes,
        })
    }
}

fn is_motion_lemma(lemma: &str) -> bool {
    [ARRIVE_VERBS, LEAVE_VERBS, PASS_VERBS, STAY_VERBS]
        .iter()
        .any(|list| list.contains(&lemma))
}

fn build_record(
    file: &str,
    sentence: &Sentence,
    analysis: &Analysis,
    inheritable: Option<TimeInfo>,
) -> Record {
    let mut notes = analysis.notes.clone();
    let mut missing = Vec::new();
    let mut inherited = false;
    let mut time = analysis.time.clone();
    let mentions_something =
        analysis.person_mentioned || analysis.place_mentioned || analysis.motion_verb_mentioned;
    if time.is_none()
        && mentions_something
        && let Some(previous_time) = inheritable
    {
        time = Some(previous_time);
        inherited = true;
        notes.push("時刻は直前の文から継承".to_string());
    }
    let motion = analysis.chosen.as_ref().map(|c| c.motion);
    let (start, end) = match time.as_ref().and_then(|t| t.value) {
        Some(value) => interval(value, motion),
        None => (None, None),
    };
    let has_clock = start.is_some() || end.is_some();
    let coarse_time = time.as_ref().and_then(|t| t.coarse.clone());
    let time_approx = time.as_ref().is_some_and(|t| t.approx);

    let triggered = mentions_something || analysis.time.is_some();
    let class = if analysis.dialogue {
        Class::OutOfScope
    } else if analysis.chosen.is_some() && has_clock {
        Class::Read
    } else if triggered {
        Class::Unreadable
    } else {
        Class::OutOfScope
    };
    if class == Class::Unreadable {
        if analysis.chosen.is_none() {
            missing.push("place".to_string());
        }
        if !has_clock {
            missing.push("time".to_string());
            if let Some(label) = &coarse_time {
                notes.push(format!("粗い時間帯のみ: {label}"));
            }
        }
    }
    Record {
        file: file.to_string(),
        line: sentence.line,
        paragraph: sentence.paragraph,
        sentence: sentence.text.clone(),
        class,
        who: analysis.who.clone(),
        place: analysis.chosen.as_ref().map(|c| c.place.clone()),
        motion,
        start,
        end,
        start_text: start.map(format_minutes),
        end_text: end.map(format_minutes),
        inherited,
        coarse_time,
        time_approx,
        missing,
        notes,
    }
}

pub fn interval(value: TimeValue, motion: Option<Motion>) -> (Option<u32>, Option<u32>) {
    match value {
        TimeValue::Point(t) if motion == Some(Motion::Leave) => (None, Some(t)),
        TimeValue::Point(t) => (Some(t), None),
        TimeValue::From(t) => (Some(t), None),
        TimeValue::Until(t) => (None, Some(t)),
        TimeValue::Range(a, b) => (Some(a), Some(b)),
    }
}

fn parse_number(text: &str) -> Option<u32> {
    if text.is_empty() || text.chars().count() > 4 {
        return None;
    }
    let mut value = 0u32;
    for c in text.chars() {
        let digit = match c {
            '0'..='9' => c as u32 - '0' as u32,
            '０'..='９' => c as u32 - '０' as u32,
            _ => return None,
        };
        value = value * 10 + digit;
    }
    Some(value)
}

fn find_clock_spans(tokens: &[Tok], default_day: u32) -> Vec<ClockSpan> {
    struct Atom {
        first: usize,
        last: usize,
        day: Option<u32>,
        minutes: u32,
        approx: bool,
        after: bool,
        link: Link,
    }
    #[derive(PartialEq, Clone, Copy)]
    enum Link {
        None,
        From,
        Until,
        Dash,
    }
    let is = |index: usize, surface: &str| tokens.get(index).is_some_and(|t| t.is_surface(surface));
    let number = |index: usize| tokens.get(index).and_then(|t| parse_number(&t.surface));
    let parse_atom = |first: usize| -> Option<Atom> {
        let mut j = first;
        let mut day = None;
        if let Some(n) = number(j)
            && is(j + 1, "日")
            && is(j + 2, "目")
            && n >= 1
        {
            day = Some(n);
            j += 3;
            if is(j, "の") {
                j += 1;
            }
        }
        let mut pm_offset = 0;
        if is(j, "午後") {
            pm_offset = 12;
            j += 1;
        }
        let hour = number(j).filter(|h| *h <= 24)?;
        if pm_offset > 0 && hour >= 12 {
            return None;
        }
        let mut minute = 0;
        if is(j + 1, "時") {
            j += 2;
            if is(j, "半") {
                minute = 30;
                j += 1;
            } else if let Some(m) = number(j)
                && (is(j + 1, "分") || is(j + 1, "分の"))
                && m < 60
            {
                minute = m;
                j += 2;
            }
        } else if (is(j + 1, ":") || is(j + 1, "："))
            && let Some(m) = number(j + 2)
            && m < 60
        {
            minute = m;
            j += 3;
        } else {
            return None;
        }
        let mut approx = false;
        let mut after = false;
        if let Some(marker) = tokens
            .get(j)
            .filter(|t| APPROX_MARKERS.contains(&t.surface.as_str()))
        {
            approx = true;
            after = AFTER_MARKERS.contains(&marker.surface.as_str());
            j += 1;
        }
        let mut link = Link::None;
        if let Some(t) = tokens.get(j) {
            match t.surface.as_str() {
                "から" => {
                    link = Link::From;
                    j += 1;
                }
                "まで" => {
                    link = Link::Until;
                    j += 1;
                }
                "〜" | "～" => {
                    link = Link::Dash;
                    j += 1;
                }
                _ => {}
            }
        }
        Some(Atom {
            first,
            last: j - 1,
            day,
            minutes: (hour + pm_offset) * 60 + minute,
            approx,
            after,
            link,
        })
    };
    let mut atoms: Vec<Atom> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        match parse_atom(i) {
            Some(atom) => {
                i = atom.last + 1;
                atoms.push(atom);
            }
            None => i += 1,
        }
    }
    let absolute =
        |day: Option<u32>, minutes: u32| (day.unwrap_or(default_day) - 1) * MINUTES_PER_DAY + minutes;
    let mut spans = Vec::new();
    let mut k = 0;
    while k < atoms.len() {
        let atom = &atoms[k];
        let next = atoms.get(k + 1);
        let joins = matches!(atom.link, Link::From | Link::Dash)
            && next.is_some_and(|n| {
                n.first == atom.last + 1 && (n.link == Link::Until || atom.link == Link::Dash)
            });
        if joins {
            let n = next.unwrap();
            spans.push(ClockSpan {
                first: atom.first,
                last: n.last,
                value: TimeValue::Range(
                    absolute(atom.day, atom.minutes),
                    absolute(n.day.or(atom.day), n.minutes),
                ),
                approx: atom.approx || n.approx,
                after: false,
            });
            k += 2;
            continue;
        }
        let at = absolute(atom.day, atom.minutes);
        let value = match atom.link {
            Link::From => TimeValue::From(at),
            Link::Until => TimeValue::Until(at),
            _ => TimeValue::Point(at),
        };
        spans.push(ClockSpan {
            first: atom.first,
            last: atom.last,
            value,
            approx: atom.approx,
            after: atom.after,
        });
        k += 1;
    }
    spans
}

fn select_clock(spans: &[ClockSpan], reference_idx: Option<usize>) -> Option<&ClockSpan> {
    match reference_idx {
        None => spans.first(),
        Some(idx) => spans
            .iter()
            .filter(|s| s.last < idx)
            .max_by_key(|s| s.last)
            .or_else(|| {
                spans
                    .iter()
                    .filter(|s| s.first > idx)
                    .min_by_key(|s| s.first)
            }),
    }
}

fn find_coarse(tokens: &[Tok]) -> Option<String> {
    tokens
        .iter()
        .find(|t| COARSE_WORDS.contains(&t.surface.as_str()))
        .map(|t| t.surface.clone())
}

fn find_preds(tokens: &[Tok]) -> Vec<Pred> {
    let mut preds = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        if !(tok.is_pos("動詞") && tok.pos1 == "自立") {
            continue;
        }
        let mut lemma = tok.base.clone();
        if lemma == "する"
            && i > 0
            && tokens[i - 1].is_pos("名詞")
            && tokens[i - 1].pos1 == "サ変接続"
        {
            lemma = format!("{}する", tokens[i - 1].surface);
        }
        let following = &tokens[i + 1..];
        let negated = following
            .iter()
            .take(3)
            .take_while(|t| !t.is_surface("、"))
            .any(|t| {
                matches!(t.base.as_str(), "ない" | "ぬ" | "ず")
                    && (t.is_pos("助動詞") || t.is_pos("形容詞"))
            });
        let en_route = following.iter().take(2).any(|t| t.is_surface("途中"));
        let away = LEAVE_VERBS.contains(&lemma.as_str())
            && following.first().is_some_and(|t| t.is_surface("て"))
            && following.get(1).is_some_and(|t| t.base == "いる");
        preds.push(Pred {
            idx: i,
            lemma,
            negated,
            en_route,
            away,
        });
    }
    preds
}

fn governing(preds: &[Pred], after: usize) -> Option<&Pred> {
    preds.iter().find(|p| p.idx > after)
}

fn find_person_groups(
    tokens: &[Tok],
    entity_of: &[Option<Entity>],
    viewpoint: &str,
) -> Vec<PersonGroup> {
    let person_at = |i: usize| -> Option<String> {
        match entity_of.get(i)? {
            Some(Entity::Person(id)) => Some(id.clone()),
            Some(Entity::Speaker) => Some(viewpoint.to_string()),
            _ => None,
        }
    };
    let mut groups = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let Some(first) = person_at(i) else {
            i += 1;
            continue;
        };
        let mut members = vec![first];
        let mut cursor = i + 1;
        loop {
            if tokens
                .get(cursor)
                .is_some_and(|t| PERSON_SUFFIXES.contains(&t.surface.as_str()))
            {
                cursor += 1;
            }
            let connector = tokens
                .get(cursor)
                .is_some_and(|t| LIST_CONNECTORS.contains(&t.surface.as_str()));
            match (connector, person_at(cursor + 1)) {
                (true, Some(next)) => {
                    members.push(next);
                    cursor += 2;
                }
                _ => break,
            }
        }
        let particle_token = tokens.get(cursor).filter(|t| t.is_pos("助詞"));
        groups.push(PersonGroup {
            members,
            particle: particle_token.map(|t| t.surface.clone()),
            particle_idx: particle_token.map(|_| cursor),
        });
        i = cursor.max(i + 1);
    }
    groups
}

fn case_of(particle: &str) -> Option<String> {
    if CASE_PARTICLES.contains(&particle) {
        return Some(particle.to_string());
    }
    for case in CASE_PARTICLES {
        if let Some(rest) = particle.strip_prefix(case)
            && matches!(rest, "は" | "も")
        {
            return Some(case.to_string());
        }
    }
    None
}

fn find_place_refs(
    tokens: &[Tok],
    entity_of: &[Option<Entity>],
    owner_room: Option<&str>,
) -> Vec<PlaceRef> {
    let mut refs = Vec::new();
    for (i, entity) in entity_of.iter().enumerate() {
        let place = match entity {
            Some(Entity::Place(id)) => id.clone(),
            Some(Entity::OwnRoom) => match owner_room {
                Some(room) => room.to_string(),
                None => continue,
            },
            _ => continue,
        };
        let mut cursor = i + 1;
        let mut relation = Relation::Direct;
        if tokens.get(cursor).is_some_and(|t| t.is_surface("の")) {
            match tokens.get(cursor + 1) {
                Some(noun) if NEAR_NOUNS.contains(&noun.surface.as_str()) => {
                    relation = Relation::Near;
                    cursor += 2;
                }
                Some(noun) if INSIDE_NOUNS.contains(&noun.surface.as_str()) => {
                    cursor += 2;
                }
                _ => relation = Relation::Modifier,
            }
        }
        let particle_token = if relation == Relation::Modifier {
            None
        } else {
            tokens.get(cursor).filter(|t| t.is_pos("助詞"))
        };
        refs.push(PlaceRef {
            place,
            surface: tokens[i].surface.clone(),
            relation,
            particle: particle_token.and_then(|t| case_of(&t.surface)),
            particle_idx: particle_token.map(|_| cursor),
        });
    }
    refs
}

fn role_for(particle: &str, lemma: &str) -> Option<Motion> {
    let in_list = |list: &[&str]| list.contains(&lemma);
    match particle {
        "で" => {
            if in_list(LEAVE_VERBS) {
                Some(Motion::Leave)
            } else if in_list(ARRIVE_VERBS) || in_list(PASS_VERBS) {
                None
            } else {
                Some(Motion::Stay)
            }
        }
        "に" | "へ" => {
            if in_list(ARRIVE_VERBS) {
                Some(Motion::Arrive)
            } else if in_list(STAY_VERBS) || in_list(EXISTENTIAL_VERBS) {
                Some(Motion::Stay)
            } else {
                None
            }
        }
        "まで" => in_list(ARRIVE_VERBS).then_some(Motion::Arrive),
        "を" => {
            if in_list(LEAVE_VERBS) {
                Some(Motion::Leave)
            } else if in_list(PASS_VERBS) {
                Some(Motion::Pass)
            } else if in_list(PLACE_OBJECT_VERBS) {
                Some(Motion::Arrive)
            } else {
                None
            }
        }
        "から" => (in_list(LEAVE_VERBS) || in_list(ARRIVE_VERBS) || in_list(PASS_VERBS))
            .then_some(Motion::Leave),
        _ => None,
    }
}

fn choose_place(
    place_refs: &[PlaceRef],
    preds: &[Pred],
    notes: &mut Vec<String>,
) -> Option<Chosen> {
    let mut candidates: Vec<Chosen> = Vec::new();
    for place_ref in place_refs {
        let label = &place_ref.surface;
        if place_ref.relation == Relation::Modifier {
            notes.push(format!(
                "場所「{label}」: 連体修飾の「の」だけで格助詞が付かない"
            ));
            continue;
        }
        if place_ref.relation == Relation::Near {
            notes.push(format!(
                "場所「{label}」: 「の前」「の横」など近傍を表す語が続く(場所そのものではない)"
            ));
            continue;
        }
        let (Some(particle), Some(particle_idx)) =
            (place_ref.particle.as_deref(), place_ref.particle_idx)
        else {
            notes.push(format!(
                "場所「{label}」: 格助詞(で/に/へ/を/から/まで)が続かない"
            ));
            continue;
        };
        let Some(pred) = governing(preds, particle_idx) else {
            notes.push(format!("場所「{label}」: {particle} の後ろに述語がない"));
            continue;
        };
        if pred.negated {
            notes.push(format!("場所「{label}」: {} が否定されている", pred.lemma));
            continue;
        }
        if pred.en_route {
            notes.push(format!(
                "場所「{label}」: {} の後に「途中」が続く(まだ着いていない)",
                pred.lemma
            ));
            continue;
        }
        if pred.away {
            notes.push(format!(
                "場所「{label}」: {} の後に「ている」が続く(その場所を離れた状態を表す)",
                pred.lemma
            ));
            continue;
        }
        match role_for(particle, &pred.lemma) {
            Some(motion) => candidates.push(Chosen {
                place: place_ref.place.clone(),
                motion,
                pred_idx: pred.idx,
            }),
            None => notes.push(format!(
                "場所「{label}」: {particle} + {} は場所を表す移動/滞在の組み合わせではない",
                pred.lemma
            )),
        }
    }
    candidates.into_iter().next()
}

fn who_for(
    groups: &[PersonGroup],
    preds: &[Pred],
    pred_idx: Option<usize>,
) -> (Vec<String>, Vec<String>) {
    let governed = |g: &&PersonGroup| match pred_idx {
        None => true,
        Some(target) => g
            .particle_idx
            .and_then(|idx| governing(preds, idx))
            .is_some_and(|p| p.idx == target),
    };
    let lemma = pred_idx
        .and_then(|target| preds.iter().find(|p| p.idx == target))
        .map(|p| p.lemma.as_str())
        .unwrap_or("");
    let mut subjects: Vec<String> = Vec::new();
    let mut companions: Vec<String> = Vec::new();
    for group in groups.iter().filter(governed) {
        let particle = group.particle.as_deref().unwrap_or("");
        let is_companion =
            particle == "と" || (MEETING_VERBS.contains(&lemma) && matches!(particle, "を" | "に"));
        if SUBJECT_PARTICLES.contains(&particle) {
            subjects.extend(group.members.iter().cloned());
        } else if is_companion {
            companions.extend(group.members.iter().cloned());
        }
    }
    (dedupe(subjects), dedupe(companions))
}

pub fn mentions_death(tokens: &[Tok]) -> bool {
    let breath_taken = tokens.windows(3).any(|w| {
        w[0].is_surface("息") && w[1].is_surface("を") && w[2].base == "引き取る"
    });
    breath_taken
        || find_preds(tokens)
            .iter()
            .any(|p| !p.negated && DEATH_VERBS.contains(&p.lemma.as_str()))
}

fn dedupe(items: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}
