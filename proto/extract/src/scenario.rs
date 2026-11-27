use crate::check::{Diagnostic, Severity, Sources};
use crate::entities::{Entities, PersonSpec, PlaceSpec};
use crate::md::{self, Doc, Table};
use crate::rules::{Extractor, format_day_span, mentions_death};
use std::collections::HashMap;
use std::error::Error;
use std::path::Path;

pub const PERSONS_FILE: &str = "登場人物.md";
pub const PLACES_FILE: &str = "場所.md";
pub const SECRETS_FILE: &str = "秘密.md";
pub const TIMELINE_FILE: &str = "行動表.md";
pub const CARDS_FILE: &str = "カード.md";
pub const GOALS_FILE: &str = "目標.md";
pub const RULES_FILE: &str = "ルール.md";
pub const DEDUCTIONS_FILE: &str = "推理.md";
pub const ACTIONS_FILE: &str = "アクション.md";
pub const PLAYER_ROLE: &str = "プレイヤー";
const UNACHIEVABLE_WORD: &str = "達成できない";
const CULPRIT_PREFIX: &str = "犯人は";
const PHASE_SEPARATOR: char = '→';
const ACTION_PHASE: &str = "アクション";
const POWER_COLUMN: &str = "パワー";
const CULPRIT_WORD: &str = "犯人";
const EVERYONE_WORD: &str = "全員";
const ALLOWED: &str = "できる";
const FORBIDDEN: &str = "できない";
pub const GOAL_FORMS: &str = "読める条件: 「投票で犯人を指名する」「投票で人物が犯人に指名されない」「人物が犯人ではない」「カード「名前」が公開されない」「カード「名前」を手に入れる」「「事実」が公開されない」「「事実」が公開される」「密談で人物に「事実」を伝える」「アクション「名前」が成功する」「アクション「名前」が成功しない」";
pub const ACTION_FORMS: &str = "読める条件: 「対象よりパワーが高い」「パワーが N 以上」「対象を正しく選ぶ」";
pub const POWER_FORMS: &str = "書ける値: 「+2」のような正の整数。空なら、カードでパワーは増えない";
pub const GATE_FORMS: &str = "書ける条件: 「2 回目の調査から」「カード「名前」の公開後」。空なら最初から出ている";
pub const DRAWER_FORMS: &str = "書き方: 「人物、人物 だけ」「人物 以外」。空なら誰でも引ける";
pub const DISCLOSURE_FORMS: &str = "書ける値: 「必ず公開」「公開できない」。空なら、引いた人が公開するかを選ぶ";
pub const LIAR_FORMS: &str = "書ける値: 「犯人だけ」「全員」";
const GATE_COLUMN: &str = "出る条件";
const DRAWER_COLUMN: &str = "引ける人";
const DISCLOSURE_COLUMN: &str = "公開";
const DESCRIPTIVE_RULES: [&str; 4] = ["被害者", "同票のとき", "進行役", "プレイ時間"];
pub const PHASES_EXAMPLE: &str = "調査(2 トークン)→ 議論 10 分 → 調査(2 トークン)→ 議論 15 分 → 投票";
const MINUTES_PER_DAY: u32 = 24 * 60;
const VIEWPOINT_SUFFIX: &str = "から見て";

pub struct Person {
    pub name: String,
    pub aliases: Vec<(String, Option<String>)>,
    pub role: String,
    pub intro: String,
    pub room: String,
    pub power: u32,
}

pub struct Secret {
    pub line: usize,
    pub text: String,
    pub knowers: Vec<String>,
    pub cards: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Gate {
    #[default]
    Always,
    Investigation(u32),
    After(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Drawers {
    #[default]
    Anyone,
    Only(Vec<String>),
    Except(Vec<String>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Disclosure {
    #[default]
    Free,
    MustOpen,
    Sealed,
}

#[derive(Default)]
pub struct Card {
    pub line: usize,
    pub name: String,
    pub facts: Vec<String>,
    pub owner: Option<String>,
    pub place: String,
    pub gate: Gate,
    pub drawers: Drawers,
    pub disclosure: Disclosure,
    pub power: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    VoteCulprit,
    CardNotPublic(String),
    NotAccused(String),
    NotCulprit(String),
    Obtain(String),
    FactNotPublic(String),
    FactPublic(String),
    WhisperTo(String, String),
    ActionSucceeds(String),
    ActionFails(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Actors {
    Named(String),
    Culprit,
    Everyone,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionTarget {
    Person(String),
    Role { role: String, holder: String, fact: String },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Success {
    Outpower,
    PowerAtLeast(u32),
    RightChoice,
}

pub struct Action {
    pub line: usize,
    pub name: String,
    pub actors: Vec<Actors>,
    pub target: ActionTarget,
    pub target_text: String,
    pub success: Success,
    pub success_text: String,
}

pub struct Goal {
    pub line: usize,
    pub person: String,
    pub name: String,
    pub text: String,
    pub condition: Condition,
    pub declared_unachievable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    Investigate(u32),
    Discuss,
    Whisper,
    Vote,
}

#[derive(Default)]
pub struct Rules {
    pub phases: Vec<Phase>,
    pub phases_line: usize,
    pub action_phase: bool,
    pub culprit: Option<String>,
    pub culprit_line: usize,
    pub hide: bool,
    pub hide_line: usize,
    pub player_count: Option<(usize, usize)>,
    pub accomplices: Vec<String>,
    pub accomplices_line: usize,
    pub whisper: Option<bool>,
    pub whisper_line: usize,
    pub give: bool,
    pub belongings: bool,
    pub own_room_closed: bool,
    pub everyone_lies: bool,
    pub liars_line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Conclusion {
    Culprit(String),
    Fact(String),
}

pub struct Deduction {
    pub line: usize,
    pub text: String,
    pub conclusion: Conclusion,
    pub premises: Vec<String>,
    pub defeaters: Vec<String>,
}

#[derive(Default)]
pub struct Game {
    pub cards: Vec<Card>,
    pub secrets: Vec<Secret>,
    pub goals: Vec<Goal>,
    pub rules: Rules,
    pub deductions: Vec<Deduction>,
    pub has_deductions: bool,
    pub actions: Vec<Action>,
    pub action_names: Vec<String>,
    pub has_actions_file: bool,
}

pub fn culprit_fact(person: &str) -> String {
    format!("{CULPRIT_PREFIX}{person}である")
}

fn parse_phases(cell: &str) -> Result<(Vec<Phase>, bool), String> {
    let mut phases = Vec::new();
    let mut items: Vec<&str> = cell.split(PHASE_SEPARATOR).map(str::trim).collect();
    let action = items.last().is_some_and(|item| item.starts_with(ACTION_PHASE));
    if action {
        items.pop();
        if !items.last().is_some_and(|item| item.starts_with("投票")) {
            return Err("アクションは、投票のあとに 1 回だけ書く".to_string());
        }
    }
    for item in items {
        if item.starts_with("調査") {
            let digits: String = item.chars().filter(|c| c.is_ascii_digit()).collect();
            let tokens = digits
                .parse::<u32>()
                .map_err(|_| format!("「{item}」にトークンの数がない"))?;
            phases.push(Phase::Investigate(tokens));
        } else if item.starts_with("議論") {
            phases.push(Phase::Discuss);
        } else if item.starts_with("密談") {
            phases.push(Phase::Whisper);
        } else if item.starts_with("投票") {
            phases.push(Phase::Vote);
        } else if item.starts_with(ACTION_PHASE) {
            return Err("アクションは、投票のあとに 1 回だけ書く".to_string());
        } else {
            return Err(format!("「{item}」が、調査・議論・密談・投票のどれでもない"));
        }
    }
    match phases.last() {
        Some(Phase::Vote) => Ok((phases, action)),
        _ => Err("進行の最後が投票ではない".to_string()),
    }
}

fn parse_power(cell: &str) -> Result<u32, String> {
    let cell = cell.trim();
    match cell.is_empty() {
        true => Ok(0),
        false => cell
            .parse::<u32>()
            .map_err(|_| format!("パワー「{cell}」は 0 以上の整数で書く")),
    }
}

fn parse_card_power(cell: &str) -> Result<u32, String> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Ok(0);
    }
    match cell.strip_prefix('+').unwrap_or(cell).trim().parse::<u32>() {
        Ok(power) if power >= 1 => Ok(power),
        _ => Err(format!("パワー「{cell}」を読めない")),
    }
}

fn parse_success(cell: &str) -> Result<Success, String> {
    let body = cell.trim();
    if body == "対象よりパワーが高い" {
        return Ok(Success::Outpower);
    }
    if body == "対象を正しく選ぶ" {
        return Ok(Success::RightChoice);
    }
    if let Some(number) = body.strip_prefix("パワーが").and_then(|rest| rest.strip_suffix("以上"))
        && let Ok(threshold) = number.trim().parse::<u32>()
    {
        return Ok(Success::PowerAtLeast(threshold));
    }
    Err(format!("成功の条件「{body}」を読めない"))
}

fn parse_gate(cell: &str) -> Result<Gate, String> {
    let cell = cell.trim();
    if cell.is_empty() {
        return Ok(Gate::Always);
    }
    if let Some(name) = cell.strip_prefix("カード「").and_then(|rest| rest.strip_suffix("」の公開後")) {
        return Ok(Gate::After(name.to_string()));
    }
    let digits: String = cell.chars().filter(|c| c.is_ascii_digit()).collect();
    match (cell.ends_with("回目の調査から"), digits.parse::<u32>()) {
        (true, Ok(number)) if number >= 1 => Ok(Gate::Investigation(number)),
        _ => Err(format!("出る条件「{cell}」を読めない")),
    }
}

fn parse_disclosure(cell: &str) -> Result<Disclosure, String> {
    match cell.trim() {
        "" | "自由" => Ok(Disclosure::Free),
        "必ず公開" => Ok(Disclosure::MustOpen),
        "公開できない" => Ok(Disclosure::Sealed),
        other => Err(format!("公開「{other}」を読めない")),
    }
}

fn parse_condition(cell: &str, entities: &Entities) -> Result<Condition, String> {
    let body = cell.split(['(', '（']).next().unwrap_or("").trim();
    let person = |name: &str| {
        entities
            .person_id(name.trim())
            .map(str::to_string)
            .ok_or_else(|| format!("人物「{}」が {PERSONS_FILE} にない", name.trim()))
    };
    if body == "投票で犯人を指名する" {
        return Ok(Condition::VoteCulprit);
    }
    if let Some(name) = body
        .strip_prefix("カード「")
        .and_then(|rest| rest.strip_suffix("」が公開されない"))
    {
        return Ok(Condition::CardNotPublic(name.to_string()));
    }
    if let Some(name) = body
        .strip_prefix("カード「")
        .and_then(|rest| rest.strip_suffix("」を手に入れる"))
    {
        return Ok(Condition::Obtain(name.to_string()));
    }
    if let Some((name, fact)) = body
        .strip_prefix("密談で")
        .and_then(|rest| rest.strip_suffix("」を伝える"))
        .and_then(|rest| rest.split_once("に「"))
    {
        return person(name).map(|person| Condition::WhisperTo(person, fact.to_string()));
    }
    if let Some(fact) = body.strip_prefix('「').and_then(|rest| rest.strip_suffix("」が公開されない")) {
        return Ok(Condition::FactNotPublic(fact.to_string()));
    }
    if let Some(fact) = body.strip_prefix('「').and_then(|rest| rest.strip_suffix("」が公開される")) {
        return Ok(Condition::FactPublic(fact.to_string()));
    }
    if let Some(name) = body
        .strip_prefix("投票で")
        .and_then(|rest| rest.strip_suffix("が犯人に指名されない"))
    {
        return person(name).map(Condition::NotAccused);
    }
    if let Some(name) = body.strip_suffix("が犯人ではない") {
        return person(name).map(Condition::NotCulprit);
    }
    if let Some(name) = body
        .strip_prefix("アクション「")
        .and_then(|rest| rest.strip_suffix("」が成功する"))
    {
        return Ok(Condition::ActionSucceeds(name.to_string()));
    }
    if let Some(name) = body
        .strip_prefix("アクション「")
        .and_then(|rest| rest.strip_suffix("」が成功しない"))
    {
        return Ok(Condition::ActionFails(name.to_string()));
    }
    Err(format!("条件「{body}」を読めない"))
}

pub struct Place {
    pub name: String,
    pub aliases: Vec<String>,
}

pub struct Edge {
    pub line: usize,
    pub a: String,
    pub b: String,
    pub door: String,
    pub seconds: u32,
}

pub struct World {
    pub persons: Vec<Person>,
    pub places: Vec<Place>,
    pub edges: Vec<Edge>,
    pub sights: Vec<(String, String)>,
    pub unparsed_flowchart_lines: usize,
}

pub struct Event {
    pub line: usize,
    pub start: u32,
    pub end: u32,
    pub place: String,
    pub who: Vec<String>,
    pub dead: Option<String>,
}

pub struct Witness {
    pub line: usize,
    pub text: String,
    pub viewer: String,
    pub from: String,
    pub seen: Option<String>,
    pub seen_place: String,
    pub start: u32,
    pub end: u32,
}

pub struct HandoutRow {
    pub line: usize,
    pub start: u32,
    pub end: u32,
    pub place: String,
    pub action: String,
    pub companions: Vec<String>,
}

pub struct HandoutTable {
    pub header_line: usize,
    pub rows: Vec<HandoutRow>,
}

#[derive(Clone)]
pub struct TimelineRow {
    pub person: String,
    pub line: usize,
    pub start: u32,
    pub end: u32,
    pub place: String,
    pub death: bool,
}

impl TimelineRow {
    pub fn time_text(&self) -> String {
        format_day_span(self.start, self.end)
    }
}

pub struct TableStat {
    pub file: String,
    pub table: String,
    pub parsed: usize,
    pub total: usize,
}

pub struct Loader<'a> {
    pub dir: &'a Path,
    pub diagnostics: Vec<Diagnostic>,
    pub sources: Sources,
    pub stats: Vec<TableStat>,
}

fn split_list(cell: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for c in cell.chars() {
        match c {
            '(' | '（' => {
                depth += 1;
                current.push(c);
            }
            ')' | '）' => {
                depth -= 1;
                current.push(c);
            }
            '、' | ',' | '，' if depth <= 0 => {
                items.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    items.push(current.trim().to_string());
    items.retain(|item| !item.is_empty());
    items
}

fn parse_alias(item: &str) -> Result<(String, Option<String>), String> {
    let Some(open) = item.find(['(', '（']) else {
        return Ok((item.to_string(), None));
    };
    let surface = item[..open].trim().to_string();
    let inner = item[open..].trim_matches(|c| matches!(c, '(' | '（' | ')' | '）'));
    match inner.trim().strip_suffix(VIEWPOINT_SUFFIX) {
        Some(viewpoint) if !surface.is_empty() => {
            Ok((surface, Some(viewpoint.trim().to_string())))
        }
        _ => Err(format!(
            "別名「{item}」の括弧が読めない。「呼び名(人物名{VIEWPOINT_SUFFIX})」の形で書く"
        )),
    }
}

fn parse_day(text: &str) -> Option<u32> {
    text.trim()
        .strip_suffix("日目")
        .unwrap_or(text.trim())
        .parse::<u32>()
        .ok()
        .filter(|day| *day >= 1)
}

fn parse_time_point(text: &str, fallback_day: Option<u32>) -> Result<(u32, u32), String> {
    let (day, clock) = match text.split_once("日目") {
        Some((day, clock)) => (
            Some(parse_day(day).ok_or_else(|| format!("日付「{day}日目」が読めない"))?),
            clock,
        ),
        None => (fallback_day, text),
    };
    let day = day.ok_or_else(|| {
        format!("時刻「{text}」に日付がなく、{TIMELINE_FILE} に default_day の宣言もない")
    })?;
    let (hour, minute) = clock
        .split_once([':', '：'])
        .ok_or_else(|| format!("時刻「{clock}」が H:MM の形ではない"))?;
    let hour: u32 = hour
        .parse()
        .map_err(|_| format!("時「{hour}」が数字ではない"))?;
    let minute: u32 = minute
        .parse()
        .map_err(|_| format!("分「{minute}」が数字ではない"))?;
    if hour > 23 || minute > 59 {
        return Err(format!("時刻「{clock}」が 0:00〜23:59 の範囲にない"));
    }
    Ok((day, (day - 1) * MINUTES_PER_DAY + hour * 60 + minute))
}

pub fn parse_time_cell(cell: &str, default_day: Option<u32>) -> Result<(u32, u32), String> {
    let compact: String = cell.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Err("時刻が空".to_string());
    }
    let parts: Vec<&str> = compact.split(['〜', '～', '~']).collect();
    match parts.as_slice() {
        [point] => {
            let (_, at) = parse_time_point(point, default_day)?;
            Ok((at, at))
        }
        [start, end] => {
            let (start_day, start) = parse_time_point(start, default_day)?;
            let (_, end) = parse_time_point(end, Some(start_day))?;
            if end < start {
                return Err(format!(
                    "終わりの時刻が始まりより前になっている。日をまたぐなら「{start_day}日目 23:50〜{}日目 0:10」のように終わりにも日付を書く",
                    start_day + 1
                ));
            }
            Ok((start, end))
        }
        _ => Err(format!("時刻「{cell}」に「〜」が 2 つ以上ある")),
    }
}

fn parse_edge_label(label: &str) -> Result<(String, u32), String> {
    let words: Vec<&str> = label.split_whitespace().collect();
    let Some(last) = words.last() else {
        return Err("ラベルが空".to_string());
    };
    let seconds = if let Some(n) = last.strip_suffix('秒') {
        n.parse::<u32>().ok()
    } else if let Some(n) = last.strip_suffix('分') {
        n.parse::<u32>().ok().map(|minutes| minutes * 60)
    } else {
        None
    };
    let seconds = seconds
        .ok_or_else(|| format!("ラベル「{label}」の最後が「N秒」または「N分」ではない"))?;
    Ok((words[..words.len() - 1].join(" "), seconds))
}

impl<'a> Loader<'a> {
    pub fn new(dir: &'a Path) -> Self {
        Self {
            dir,
            diagnostics: Vec::new(),
            sources: Sources::default(),
            stats: Vec::new(),
        }
    }

    fn error(&mut self, code: &'static str, file: &str, line: usize, message: String) {
        self.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code,
            file: file.to_string(),
            line,
            message,
            notes: Vec::new(),
            ..Default::default()
        });
    }

    fn open(&mut self, file: &str) -> Result<Doc, Box<dyn Error>> {
        let doc = md::load(&self.dir.join(file))
            .map_err(|e| format!("{file} を読めない: {e}"))?;
        self.sources.insert(file, doc.lines.clone());
        Ok(doc)
    }

    fn columns(&mut self, file: &str, table: &Table, names: &[&str]) -> Option<Vec<usize>> {
        let mut indexes = Vec::new();
        for name in names {
            match table.column(name) {
                Some(index) => indexes.push(index),
                None => {
                    self.error(
                        "table-column",
                        file,
                        table.header_line,
                        format!("表に「{name}」の列がない"),
                    );
                    return None;
                }
            }
        }
        for (line, message) in &table.malformed {
            self.error("table-row", file, *line, message.clone());
        }
        Some(indexes)
    }

    fn stat(&mut self, file: &str, table: &Table, parsed: usize) {
        self.stats.push(TableStat {
            file: file.to_string(),
            table: table.heading.clone().unwrap_or_default(),
            parsed,
            total: table.rows.len() + table.malformed.len(),
        });
    }

    pub fn load_world(&mut self) -> Result<World, Box<dyn Error>> {
        let mut persons: Vec<Person> = Vec::new();
        let doc = self.open(PERSONS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(PERSONS_FILE, table, &["名前", "別名", "役割", "一人称", "自室"])
            else {
                self.stat(PERSONS_FILE, table, 0);
                continue;
            };
            let intro_column = table.column("紹介");
            let power_column = table.column(POWER_COLUMN);
            let mut parsed = 0;
            for row in &table.rows {
                let name = row.cells[c[0]].clone();
                if name.is_empty() {
                    self.error("table-row", PERSONS_FILE, row.line, "名前が空".to_string());
                    continue;
                }
                let power_cell = power_column.map(|column| row.cells[column].clone()).unwrap_or_default();
                let power = match parse_power(&power_cell) {
                    Ok(power) => power,
                    Err(message) => {
                        self.mark_error("table-row", PERSONS_FILE, row.line, &power_cell, message, Vec::new());
                        0
                    }
                };
                let aliases: Result<Vec<_>, _> = split_list(&row.cells[c[1]])
                    .iter()
                    .map(|item| parse_alias(item))
                    .collect();
                match aliases {
                    Ok(aliases) => {
                        persons.push(Person {
                            name,
                            aliases,
                            role: row.cells[c[2]].clone(),
                            intro: intro_column
                                .map(|column| row.cells[column].clone())
                                .unwrap_or_default(),
                            room: row.cells[c[4]].clone(),
                            power,
                        });
                        parsed += 1;
                    }
                    Err(message) => self.error("table-row", PERSONS_FILE, row.line, message),
                }
            }
            self.stat(PERSONS_FILE, table, parsed);
        }

        let mut places: Vec<Place> = Vec::new();
        let doc = self.open(PLACES_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(PLACES_FILE, table, &["名前", "別名", "階", "屋外か"]) else {
                self.stat(PLACES_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let name = row.cells[c[0]].clone();
                let outdoor = row.cells[c[3]].as_str();
                if name.is_empty() {
                    self.error("table-row", PLACES_FILE, row.line, "名前が空".to_string());
                } else if !matches!(outdoor, "はい" | "いいえ") {
                    self.error(
                        "table-row",
                        PLACES_FILE,
                        row.line,
                        format!("屋外か「{outdoor}」は「はい」か「いいえ」で書く"),
                    );
                } else {
                    places.push(Place {
                        name,
                        aliases: split_list(&row.cells[c[1]]),
                    });
                    parsed += 1;
                }
            }
            self.stat(PLACES_FILE, table, parsed);
        }
        let place_name = |surface: &str| {
            places
                .iter()
                .find(|p| p.name == surface || p.aliases.iter().any(|a| a == surface))
                .map(|p| p.name.clone())
        };

        let person_names: Vec<String> = persons.iter().map(|p| p.name.clone()).collect();
        for (index, person) in persons.iter().enumerate() {
            let line = doc_line_of(&self.sources, PERSONS_FILE, &person.name).unwrap_or(index + 1);
            if !person.room.is_empty() && place_name(&person.room).is_none() {
                self.error(
                    "unknown-place",
                    PERSONS_FILE,
                    line,
                    format!("自室「{}」が {PLACES_FILE} にない", person.room),
                );
            }
            for (surface, viewpoint) in &person.aliases {
                if let Some(viewpoint) = viewpoint
                    && !person_names.contains(viewpoint)
                {
                    self.error(
                        "unknown-person",
                        PERSONS_FILE,
                        line,
                        format!("別名「{surface}」の視点「{viewpoint}」が登場人物の名前にない"),
                    );
                }
            }
        }

        let mut edges = Vec::new();
        let mut sights = Vec::new();
        let mut unparsed_flowchart_lines = 0;
        if doc.mermaid.is_empty() {
            self.error(
                "flowchart",
                PLACES_FILE,
                1,
                "mermaid の flowchart がない".to_string(),
            );
        }
        for block in &doc.mermaid {
            let graph = md::parse_flowchart(block);
            for (line, text) in &graph.unparsed {
                unparsed_flowchart_lines += 1;
                self.error(
                    "flowchart",
                    PLACES_FILE,
                    *line,
                    format!("flowchart の行「{text}」を読めない。「部屋 ---|扉の名前 N秒| 部屋」の形で書く"),
                );
            }
            for (line, node) in &graph.nodes {
                if place_name(node).is_none() {
                    self.error(
                        "unknown-place",
                        PLACES_FILE,
                        *line,
                        format!("flowchart の「{node}」が場所の表にない"),
                    );
                }
            }
            for edge in &graph.edges {
                let ends = [&edge.left, &edge.right].map(|node| place_name(node));
                for (node, resolved) in [&edge.left, &edge.right].iter().zip(&ends) {
                    if resolved.is_none() {
                        self.error(
                            "unknown-place",
                            PLACES_FILE,
                            edge.line,
                            format!("flowchart の「{node}」が場所の表にない"),
                        );
                    }
                }
                if edge.dotted {
                    if let [Some(a), Some(b)] = ends {
                        sights.push((a, b));
                    }
                    continue;
                }
                let label = match &edge.label {
                    Some(label) => parse_edge_label(label),
                    None => Err("線にラベル(扉の名前と秒数)がない".to_string()),
                };
                match (ends, label) {
                    ([Some(a), Some(b)], Ok((door, seconds))) => edges.push(Edge {
                        line: edge.line,
                        a,
                        b,
                        door,
                        seconds,
                    }),
                    (_, Err(message)) => {
                        unparsed_flowchart_lines += 1;
                        self.error("flowchart", PLACES_FILE, edge.line, message);
                    }
                    _ => unparsed_flowchart_lines += 1,
                }
            }
        }
        for place in &places {
            if !edges.iter().any(|e| e.a == place.name || e.b == place.name) {
                let line = doc_line_of(&self.sources, PLACES_FILE, &place.name).unwrap_or(1);
                self.diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "isolated-place",
                    file: PLACES_FILE.to_string(),
                    line,
                    message: format!("場所「{}」が flowchart のどの線にも出てこない", place.name),
                    notes: Vec::new(),
                    ..Default::default()
                });
            }
        }
        Ok(World {
            persons,
            places,
            edges,
            sights,
            unparsed_flowchart_lines,
        })
    }

    fn persons_cell(
        &mut self,
        file: &str,
        line: usize,
        column: &str,
        cell: &str,
        entities: &Entities,
    ) -> Option<Vec<String>> {
        let mut persons = Vec::new();
        let mut ok = true;
        for name in split_list(cell) {
            match entities.person_id(&name) {
                Some(person) => persons.push(person.to_string()),
                None => {
                    self.error(
                        "unknown-person",
                        file,
                        line,
                        format!("{column}「{name}」が {PERSONS_FILE} にない"),
                    );
                    ok = false;
                }
            }
        }
        ok.then_some(persons)
    }

    fn time_and_place(
        &mut self,
        file: &str,
        line: usize,
        time_cell: &str,
        place_cell: &str,
        entities: &Entities,
        default_day: Option<u32>,
    ) -> Option<(u32, u32, String)> {
        let time = parse_time_cell(time_cell, default_day);
        let place = entities.place_id(place_cell).map(|p| p.to_string());
        if let Err(message) = &time {
            self.error("table-time", file, line, message.clone());
        }
        if place.is_none() {
            self.error(
                "unknown-place",
                file,
                line,
                format!("場所「{place_cell}」が {PLACES_FILE} にない"),
            );
        }
        let (start, end) = time.ok()?;
        Some((start, end, place?))
    }

    pub fn load_default_day(&mut self) -> Result<Option<u32>, Box<dyn Error>> {
        let doc = self.open(TIMELINE_FILE)?;
        let declared = doc
            .front_matter
            .iter()
            .find(|(_, key, _)| key == "default_day")
            .cloned();
        Ok(match &declared {
            Some((line, _, value)) => {
                let day = parse_day(value);
                if day.is_none() {
                    self.error(
                        "default-day",
                        TIMELINE_FILE,
                        *line,
                        format!("default_day「{value}」が「N日目」の形ではない"),
                    );
                }
                day
            }
            None => {
                self.error(
                    "default-day",
                    TIMELINE_FILE,
                    1,
                    "front matter に default_day の宣言がない".to_string(),
                );
                None
            }
        })
    }

    pub fn load_timeline(
        &mut self,
        extractor: &Extractor,
        default_day: Option<u32>,
    ) -> Result<(Vec<Event>, Vec<Witness>), Box<dyn Error>> {
        let entities = extractor.entities;
        let doc = self.open(TIMELINE_FILE)?;
        let mut events = Vec::new();
        let mut witnesses = Vec::new();
        for table in &doc.tables {
            let Some(c) =
                self.columns(TIMELINE_FILE, table, &["時刻", "場所", "出来事", "いた人", "目撃"])
            else {
                self.stat(TIMELINE_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let located = self.time_and_place(
                    TIMELINE_FILE,
                    row.line,
                    &row.cells[c[0]],
                    &row.cells[c[1]],
                    entities,
                    default_day,
                );
                let who =
                    self.persons_cell(TIMELINE_FILE, row.line, "いた人", &row.cells[c[3]], entities);
                let (Some((start, end, place)), Some(who)) = (located, who) else {
                    continue;
                };
                let mut ok = true;
                if who.is_empty() {
                    self.error(
                        "table-row",
                        TIMELINE_FILE,
                        row.line,
                        "いた人が空".to_string(),
                    );
                    ok = false;
                }
                let name = &row.cells[c[2]];
                let mut dead = None;
                if mentions_death(&extractor.analyzer.tokenize(name)?) {
                    let subjects = extractor.analyze(name, "")?.subjects;
                    dead = match (subjects.as_slice(), who.as_slice()) {
                        ([subject], _) if who.contains(subject) => Some(subject.clone()),
                        ([], [only]) => Some(only.clone()),
                        _ => {
                            self.error(
                                "table-row",
                                TIMELINE_FILE,
                                row.line,
                                format!(
                                    "出来事「{name}」は死亡を表すが、誰が死んだかが分からない。「人物が死亡する」と主語を書く"
                                ),
                            );
                            ok = false;
                            None
                        }
                    };
                }
                for sentence in crate::prose::split_text(&row.cells[c[4]], row.line) {
                    match extractor.analyze_sighting(&sentence.text) {
                        Ok(sighting) => witnesses.push(Witness {
                            line: row.line,
                            text: sentence.text.clone(),
                            viewer: sighting.viewer,
                            from: sighting.from,
                            seen: sighting.seen,
                            seen_place: sighting.seen_place,
                            start,
                            end,
                        }),
                        Err(message) => {
                            self.error(
                                "witness-unreadable",
                                TIMELINE_FILE,
                                row.line,
                                message.to_string(),
                            );
                            self.diagnostics.last_mut().unwrap().notes.push(
                                "例: 「早瀬透は、1階の廊下から、厨房の白石冴を見た。」".to_string(),
                            );
                            ok = false;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                events.push(Event {
                    line: row.line,
                    start,
                    end,
                    place,
                    who,
                    dead,
                });
                parsed += 1;
            }
            self.stat(TIMELINE_FILE, table, parsed);
        }
        Ok((events, witnesses))
    }

    pub fn handout_tables(
        &mut self,
        file: &str,
        doc: &Doc,
        entities: &Entities,
        default_day: Option<u32>,
    ) -> Vec<HandoutTable> {
        let mut tables = Vec::new();
        for table in &doc.tables {
            let names = ["時刻", "場所", "したこと", "一緒にいた人"];
            if names.iter().any(|name| table.column(name).is_none()) {
                continue;
            }
            let Some(c) = self.columns(file, table, &names) else {
                continue;
            };
            let mut rows = Vec::new();
            for row in &table.rows {
                let located = self.time_and_place(
                    file,
                    row.line,
                    &row.cells[c[0]],
                    &row.cells[c[1]],
                    entities,
                    default_day,
                );
                let companions =
                    self.persons_cell(file, row.line, "一緒にいた人", &row.cells[c[3]], entities);
                if let (Some((start, end, place)), Some(companions)) = (located, companions) {
                    rows.push(HandoutRow {
                        line: row.line,
                        start,
                        end,
                        place,
                        action: row.cells[c[2]].clone(),
                        companions,
                    });
                }
            }
            self.stat(file, table, rows.len());
            tables.push(HandoutTable {
                header_line: table.header_line,
                rows,
            });
        }
        tables
    }

    fn mark_error(&mut self, code: &'static str, file: &str, line: usize, mark: &str, message: String, help: Vec<String>) {
        self.diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code,
            file: file.to_string(),
            line,
            message,
            mark: mark.to_string(),
            help,
            ..Default::default()
        });
    }

    fn actors_cell(&mut self, line: usize, cell: &str, entities: &Entities) -> Option<Vec<Actors>> {
        let mut actors = Vec::new();
        let mut ok = true;
        for item in split_list(cell) {
            match item.as_str() {
                CULPRIT_WORD => actors.push(Actors::Culprit),
                EVERYONE_WORD => actors.push(Actors::Everyone),
                _ => match self.persons_cell(ACTIONS_FILE, line, "できる人", &item, entities) {
                    Some(names) => actors.extend(names.into_iter().map(Actors::Named)),
                    None => ok = false,
                },
            }
        }
        if ok && actors.is_empty() {
            self.error("table-row", ACTIONS_FILE, line, "できる人が空".to_string());
            return None;
        }
        ok.then_some(actors)
    }

    fn target_cell(
        &mut self,
        line: usize,
        cell: &str,
        secrets: &[Secret],
        entities: &Entities,
    ) -> Option<ActionTarget> {
        if cell.is_empty() {
            self.error("table-row", ACTIONS_FILE, line, "対象が空".to_string());
            return None;
        }
        if let Some(person) = entities.person_id(cell) {
            return Some(ActionTarget::Person(person.to_string()));
        }
        let holders: Vec<(String, String)> = secrets
            .iter()
            .filter_map(|secret| {
                let holder = secret
                    .text
                    .strip_prefix(cell)?
                    .strip_prefix('は')?
                    .strip_suffix("である")?;
                entities
                    .person_id(holder.trim())
                    .map(|person| (person.to_string(), secret.text.clone()))
            })
            .collect();
        let help = vec![format!("{SECRETS_FILE} に「{cell}は(人物の名前)である」のように、役を持つ人物を 1 つ書く")];
        match holders.as_slice() {
            [(holder, fact)] => Some(ActionTarget::Role {
                role: cell.to_string(),
                holder: holder.clone(),
                fact: fact.clone(),
            }),
            [] => {
                self.mark_error(
                    "action-target-unknown",
                    ACTIONS_FILE,
                    line,
                    cell,
                    format!("対象「{cell}」は、{PERSONS_FILE} の人物でも、{SECRETS_FILE} に「{cell}は人物である」と書かれた役でもない"),
                    help,
                );
                None
            }
            _ => {
                self.mark_error(
                    "action-target-unknown",
                    ACTIONS_FILE,
                    line,
                    cell,
                    format!("役「{cell}」の人物が {SECRETS_FILE} に {} つ書かれている。ちょうど 1 つ要る", holders.len()),
                    help,
                );
                None
            }
        }
    }

    fn load_actions(&mut self, game: &mut Game, entities: &Entities) -> Result<(), Box<dyn Error>> {
        let doc = self.open(ACTIONS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(ACTIONS_FILE, table, &["名前", "できる人", "対象", "成功の条件"]) else {
                self.stat(ACTIONS_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let name = row.cells[c[0]].clone();
                let (target_text, success_text) = (row.cells[c[2]].clone(), row.cells[c[3]].clone());
                if name.is_empty() {
                    self.error("table-row", ACTIONS_FILE, row.line, "名前が空".to_string());
                    continue;
                }
                if game.actions.iter().any(|action| action.name == name) {
                    self.mark_error(
                        "table-row",
                        ACTIONS_FILE,
                        row.line,
                        &name,
                        format!("アクション「{name}」が重複している"),
                        Vec::new(),
                    );
                    continue;
                }
                game.action_names.push(name.clone());
                let actors = self.actors_cell(row.line, &row.cells[c[1]], entities);
                let target = self.target_cell(row.line, &target_text, &game.secrets, entities);
                let success = match parse_success(&success_text) {
                    Ok(success) => Some(success),
                    Err(message) => {
                        self.mark_error(
                            "action-unreadable",
                            ACTIONS_FILE,
                            row.line,
                            &success_text,
                            message,
                            vec![ACTION_FORMS.to_string()],
                        );
                        None
                    }
                };
                let (Some(actors), Some(target), Some(success)) = (actors, target, success) else {
                    continue;
                };
                if success == Success::RightChoice && matches!(target, ActionTarget::Person(_)) {
                    self.mark_error(
                        "action-unreadable",
                        ACTIONS_FILE,
                        row.line,
                        &success_text,
                        format!("対象「{target_text}」は人物なので、選ぶ相手がない。「対象を正しく選ぶ」は、対象が役のときに使う"),
                        vec![ACTION_FORMS.to_string()],
                    );
                    continue;
                }
                game.actions.push(Action {
                    line: row.line,
                    name,
                    actors,
                    target,
                    target_text,
                    success,
                    success_text,
                });
                parsed += 1;
            }
            self.stat(ACTIONS_FILE, table, parsed);
        }
        Ok(())
    }

    pub fn load_game(&mut self, entities: &Entities) -> Result<Game, Box<dyn Error>> {
        let mut game = Game::default();
        let mut forgeries: Vec<(usize, String, String, String)> = Vec::new();
        let doc = self.open(CARDS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(
                CARDS_FILE,
                table,
                &["名前", "見つかる場所", "本文", "示すこと", "偽造した人", "見破るカード"],
            ) else {
                self.stat(CARDS_FILE, table, 0);
                continue;
            };
            let optional = |name: &str, row: &md::Row| -> String {
                table.column(name).map(|index| row.cells[index].trim().to_string()).unwrap_or_default()
            };
            let mut parsed = 0;
            for row in &table.rows {
                let forger = &row.cells[c[4]];
                let owner = match entities.place_id(&row.cells[c[1]]) {
                    Some(_) => None,
                    None => entities.person_id(&row.cells[c[1]]).map(str::to_string),
                };
                let gate = parse_gate(&optional(GATE_COLUMN, row));
                let disclosure = parse_disclosure(&optional(DISCLOSURE_COLUMN, row));
                let power_cell = optional(POWER_COLUMN, row);
                let power = match parse_card_power(&power_cell) {
                    Ok(power) => power,
                    Err(message) => {
                        self.mark_error(
                            "card-condition-unreadable",
                            CARDS_FILE,
                            row.line,
                            &power_cell,
                            message,
                            vec![POWER_FORMS.to_string()],
                        );
                        0
                    }
                };
                let drawer_cell = optional(DRAWER_COLUMN, row);
                let drawers = match (drawer_cell.strip_suffix("だけ"), drawer_cell.strip_suffix("以外")) {
                    _ if drawer_cell.is_empty() => Some(Drawers::Anyone),
                    (Some(names), _) => self
                        .persons_cell(CARDS_FILE, row.line, DRAWER_COLUMN, names.trim(), entities)
                        .map(Drawers::Only),
                    (_, Some(names)) => self
                        .persons_cell(CARDS_FILE, row.line, DRAWER_COLUMN, names.trim(), entities)
                        .map(Drawers::Except),
                    _ => {
                        self.mark_error(
                            "card-condition-unreadable",
                            CARDS_FILE,
                            row.line,
                            &drawer_cell,
                            format!("引ける人「{drawer_cell}」を読めない"),
                            vec![DRAWER_FORMS.to_string()],
                        );
                        None
                    }
                };
                for (result, cell, forms) in [
                    (gate.as_ref().err(), optional(GATE_COLUMN, row), GATE_FORMS),
                    (disclosure.as_ref().err(), optional(DISCLOSURE_COLUMN, row), DISCLOSURE_FORMS),
                ] {
                    if let Some(message) = result {
                        self.mark_error(
                            "card-condition-unreadable",
                            CARDS_FILE,
                            row.line,
                            &cell,
                            message.clone(),
                            vec![forms.to_string()],
                        );
                    }
                }
                let (Ok(gate), Ok(disclosure), Some(drawers)) = (gate, disclosure, drawers) else {
                    continue;
                };
                if entities.place_id(&row.cells[c[1]]).is_none() && owner.is_none() {
                    self.mark_error(
                        "unknown-place",
                        CARDS_FILE,
                        row.line,
                        &row.cells[c[1]],
                        format!("見つかる場所「{}」が {PLACES_FILE} にない", row.cells[c[1]]),
                        Vec::new(),
                    );
                } else if !forger.is_empty() && entities.person_id(forger).is_none() {
                    self.mark_error(
                        "unknown-person",
                        CARDS_FILE,
                        row.line,
                        forger,
                        format!("偽造した人「{forger}」が {PERSONS_FILE} にない"),
                        Vec::new(),
                    );
                } else {
                    forgeries.push((
                        row.line,
                        row.cells[c[0]].clone(),
                        forger.clone(),
                        row.cells[c[5]].clone(),
                    ));
                    game.cards.push(Card {
                        line: row.line,
                        name: row.cells[c[0]].clone(),
                        facts: split_list(&row.cells[c[3]]),
                        owner,
                        place: row.cells[c[1]].clone(),
                        gate,
                        drawers,
                        disclosure,
                        power,
                    });
                    parsed += 1;
                }
            }
            self.stat(CARDS_FILE, table, parsed);
        }
        let card_names: Vec<String> = game.cards.iter().map(|card| card.name.clone()).collect();
        for card in &mut game.cards {
            if let Gate::After(name) = &card.gate
                && !card_names.contains(name)
            {
                let name = name.clone();
                self.mark_error(
                    "unknown-card",
                    CARDS_FILE,
                    card.line,
                    &name,
                    format!("出る条件のカード「{name}」が {CARDS_FILE} にない"),
                    Vec::new(),
                );
                card.gate = Gate::Always;
            }
        }
        for (line, name, forger, exposer) in &forgeries {
            let exposers = split_list(exposer);
            if !forger.is_empty() && exposers.is_empty() {
                self.error(
                    "forgery-undetectable",
                    CARDS_FILE,
                    *line,
                    format!("カード「{name}」は {forger} が偽造したが、見破るカードが書かれていない"),
                );
            }
            for exposer in exposers.iter().filter(|e| !card_names.contains(e)) {
                let message = if forger.is_empty() {
                    format!("見破るカード「{exposer}」が {CARDS_FILE} にない")
                } else {
                    format!(
                        "カード「{name}」は {forger} が偽造したが、見破るカード「{exposer}」が {CARDS_FILE} にない。偽造を見破る手がかりがない"
                    )
                };
                self.mark_error("forgery-undetectable", CARDS_FILE, *line, exposer, message, Vec::new());
            }
        }
        let doc = self.open(SECRETS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(SECRETS_FILE, table, &["秘密", "知っている人", "明かされるカード"])
            else {
                self.stat(SECRETS_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let known =
                    self.persons_cell(SECRETS_FILE, row.line, "知っている人", &row.cells[c[1]], entities);
                let cards = split_list(&row.cells[c[2]]);
                let unknown_card = cards.iter().find(|name| !card_names.contains(name)).cloned();
                if let Some(name) = &unknown_card {
                    self.mark_error(
                        "unknown-card",
                        SECRETS_FILE,
                        row.line,
                        name,
                        format!("カード「{name}」が {CARDS_FILE} にない"),
                        Vec::new(),
                    );
                }
                if let (Some(knowers), None) = (known, &unknown_card) {
                    game.secrets.push(Secret {
                        line: row.line,
                        text: row.cells[c[0]].clone(),
                        knowers,
                        cards,
                    });
                    parsed += 1;
                }
            }
            self.stat(SECRETS_FILE, table, parsed);
        }
        game.has_actions_file = self.dir.join(ACTIONS_FILE).exists();
        if game.has_actions_file {
            self.load_actions(&mut game, entities)?;
        }
        let action_names = game.action_names.clone();
        let doc = self.open(GOALS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(GOALS_FILE, table, &["人物", "目標", "点数", "条件"]) else {
                self.stat(GOALS_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let person =
                    self.persons_cell(GOALS_FILE, row.line, "人物", &row.cells[c[0]], entities);
                let points = row.cells[c[2]].parse::<u32>();
                if points.is_err() {
                    self.mark_error(
                        "table-row",
                        GOALS_FILE,
                        row.line,
                        &row.cells[c[2]],
                        format!("点数「{}」が数字ではない", row.cells[c[2]]),
                        Vec::new(),
                    );
                }
                let Some(person) = person.filter(|p| p.len() == 1 && points.is_ok()) else {
                    continue;
                };
                parsed += 1;
                let text = row.cells[c[3]].clone();
                match parse_condition(&text, entities) {
                    Ok(Condition::CardNotPublic(name) | Condition::Obtain(name)) if !card_names.contains(&name) => {
                        self.mark_error(
                            "unknown-card",
                            GOALS_FILE,
                            row.line,
                            &name,
                            format!("カード「{name}」が {CARDS_FILE} にない"),
                            Vec::new(),
                        );
                    }
                    Ok(Condition::ActionSucceeds(name) | Condition::ActionFails(name))
                        if !action_names.contains(&name) =>
                    {
                        self.mark_error(
                            "unknown-action",
                            GOALS_FILE,
                            row.line,
                            &name,
                            format!("アクション「{name}」が {ACTIONS_FILE} にない"),
                            Vec::new(),
                        );
                    }
                    Ok(condition) => game.goals.push(Goal {
                        line: row.line,
                        person: person[0].clone(),
                        name: row.cells[c[1]].clone(),
                        declared_unachievable: text.contains(UNACHIEVABLE_WORD),
                        text,
                        condition,
                    }),
                    Err(message) => self.diagnostics.push(Diagnostic {
                        severity: Severity::Warning,
                        code: "goal-unreadable",
                        file: GOALS_FILE.to_string(),
                        line: row.line,
                        message: format!("{message}。この目標は、達成できるかの検査から外す"),
                        mark: text.clone(),
                        help: vec![GOAL_FORMS.to_string()],
                        ..Default::default()
                    }),
                }
            }
            self.stat(GOALS_FILE, table, parsed);
        }
        let doc = self.open(RULES_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(RULES_FILE, table, &["項目", "値"]) else {
                self.stat(RULES_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let (key, value) = (&row.cells[c[0]], &row.cells[c[1]]);
                if key.is_empty() || value.is_empty() {
                    self.error("table-row", RULES_FILE, row.line, "項目か値が空".to_string());
                    continue;
                }
                parsed += 1;
                match key.as_str() {
                    "進行" => match parse_phases(value) {
                        Ok((phases, action)) => {
                            game.rules.phases = phases;
                            game.rules.action_phase = action;
                            game.rules.phases_line = row.line;
                        }
                        Err(message) => self.mark_error(
                            "rules-unreadable",
                            RULES_FILE,
                            row.line,
                            value,
                            format!("進行を読めない。{message}"),
                            vec![
                                format!("書き方の例: {PHASES_EXAMPLE}"),
                                format!("{ACTIONS_FILE} を使うときは、最後の投票のあとに「{PHASE_SEPARATOR} {ACTION_PHASE}」を 1 回だけ足す"),
                            ],
                        ),
                    },
                    "犯人" => match entities.person_id(value) {
                        Some(person) => {
                            game.rules.culprit = Some(person.to_string());
                            game.rules.culprit_line = row.line;
                        }
                        None => self.mark_error(
                            "unknown-person",
                            RULES_FILE,
                            row.line,
                            value,
                            format!("犯人「{value}」が {PERSONS_FILE} にない"),
                            Vec::new(),
                        ),
                    },
                    "カードを隠す" => match value.as_str() {
                        ALLOWED | FORBIDDEN => {
                            game.rules.hide = value == ALLOWED;
                            game.rules.hide_line = row.line;
                        }
                        _ => self.mark_error(
                            "rules-unreadable",
                            RULES_FILE,
                            row.line,
                            value,
                            format!("「カードを隠す」の値「{value}」を読めない"),
                            vec![format!("「{ALLOWED}」か「{FORBIDDEN}」と書く")],
                        ),
                    },
                    "プレイヤーの人数" => {
                        let digits: String = value.chars().filter(|c| c.is_ascii_digit()).collect();
                        game.rules.player_count = digits.parse().ok().map(|count| (count, row.line));
                    }
                    "共犯者" => {
                        game.rules.accomplices_line = row.line;
                        if value != "なし" {
                            game.rules.accomplices = self
                                .persons_cell(RULES_FILE, row.line, "共犯者", value, entities)
                                .unwrap_or_default();
                        }
                    }
                    "密談" | "カードを渡す" | "人の持ち物を調べる" | "自分の部屋を調べる" => match value.as_str() {
                        ALLOWED | FORBIDDEN => {
                            let allowed = value == ALLOWED;
                            match key.as_str() {
                                "密談" => {
                                    game.rules.whisper = Some(allowed);
                                    game.rules.whisper_line = row.line;
                                }
                                "カードを渡す" => game.rules.give = allowed,
                                "人の持ち物を調べる" => game.rules.belongings = allowed,
                                _ => game.rules.own_room_closed = !allowed,
                            }
                        }
                        _ => self.mark_error(
                            "rules-unreadable",
                            RULES_FILE,
                            row.line,
                            value,
                            format!("「{key}」の値「{value}」を読めない"),
                            vec![format!("「{ALLOWED}」か「{FORBIDDEN}」と書く")],
                        ),
                    },
                    "嘘をつける人" => match value.as_str() {
                        "犯人だけ" | "犯人と共犯者" | "全員" => {
                            game.rules.everyone_lies = value == "全員";
                            game.rules.liars_line = row.line;
                        }
                        _ => self.mark_error(
                            "rules-unreadable",
                            RULES_FILE,
                            row.line,
                            value,
                            format!("「嘘をつける人」の値「{value}」を読めない"),
                            vec![LIAR_FORMS.to_string()],
                        ),
                    },
                    key if DESCRIPTIVE_RULES.contains(&key) => {}
                    _ => self.diagnostics.push(Diagnostic {
                        severity: Severity::Info,
                        code: "rules-unknown",
                        file: RULES_FILE.to_string(),
                        line: row.line,
                        message: format!("ルール「{key}」は、検査で使わない項目である"),
                        mark: key.clone(),
                        help: vec!["検査で使う項目: プレイヤーの人数、犯人、共犯者、進行、カードを隠す、密談、カードを渡す、人の持ち物を調べる、嘘をつける人".to_string()],
                        ..Default::default()
                    }),
                }
            }
            self.stat(RULES_FILE, table, parsed);
        }
        if !self.dir.join(DEDUCTIONS_FILE).exists() {
            return Ok(game);
        }
        game.has_deductions = true;
        let doc = self.open(DEDUCTIONS_FILE)?;
        for table in &doc.tables {
            let Some(c) = self.columns(DEDUCTIONS_FILE, table, &["結論", "根拠", "崩す事実"]) else {
                self.stat(DEDUCTIONS_FILE, table, 0);
                continue;
            };
            let mut parsed = 0;
            for row in &table.rows {
                let text = row.cells[c[0]].clone();
                let premises = split_list(&row.cells[c[1]]);
                if text.is_empty() || premises.is_empty() {
                    self.error(
                        "table-row",
                        DEDUCTIONS_FILE,
                        row.line,
                        "結論か根拠が空".to_string(),
                    );
                    continue;
                }
                let conclusion = match text.strip_prefix(CULPRIT_PREFIX) {
                    Some(rest) => {
                        let name = rest.trim_end_matches("である").trim_end_matches('だ');
                        match entities.person_id(name) {
                            Some(person) => Conclusion::Culprit(person.to_string()),
                            None => {
                                self.mark_error(
                                    "unknown-person",
                                    DEDUCTIONS_FILE,
                                    row.line,
                                    name,
                                    format!("結論の人物「{name}」が {PERSONS_FILE} にない"),
                                    Vec::new(),
                                );
                                continue;
                            }
                        }
                    }
                    None => Conclusion::Fact(text.clone()),
                };
                parsed += 1;
                game.deductions.push(Deduction {
                    line: row.line,
                    text,
                    conclusion,
                    premises,
                    defeaters: split_list(&row.cells[c[2]]),
                });
            }
            self.stat(DEDUCTIONS_FILE, table, parsed);
        }
        Ok(game)
    }
}

fn doc_line_of(sources: &Sources, file: &str, needle: &str) -> Option<usize> {
    sources.lines(file)?.iter().position(|line| {
        line.trim_start().starts_with('|')
            && md::split_cells(line).first().is_some_and(|cell| cell == needle)
    }).map(|index| index + 1)
}

pub fn person_rows(events: &[Event]) -> Vec<TimelineRow> {
    let mut rows = Vec::new();
    for event in events {
        for person in &event.who {
            rows.push(TimelineRow {
                person: person.clone(),
                line: event.line,
                start: event.start,
                end: event.end,
                place: event.place.clone(),
                death: event.dead.as_ref() == Some(person),
            });
        }
    }
    rows
}

impl World {
    pub fn in_sight(&self, from: &str, to: &str) -> bool {
        let joins = |a: &str, b: &str| (a == from && b == to) || (a == to && b == from);
        from == to
            || self.edges.iter().any(|e| joins(&e.a, &e.b))
            || self.sights.iter().any(|(a, b)| joins(a, b))
    }

    pub fn entities(&self) -> Entities {
        let persons: Vec<PersonSpec> = self
            .persons
            .iter()
            .map(|p| PersonSpec {
                name: p.name.clone(),
                aliases: p.aliases.clone(),
                room: p.room.clone(),
            })
            .collect();
        let places: Vec<PlaceSpec> = self
            .places
            .iter()
            .map(|p| PlaceSpec {
                name: p.name.clone(),
                aliases: p.aliases.clone(),
            })
            .collect();
        let doors: Vec<String> = self
            .edges
            .iter()
            .map(|e| e.door.clone())
            .filter(|door| !door.is_empty())
            .collect();
        Entities::from_tables(&persons, &places, &doors)
    }
}

pub struct TravelGraph {
    index: HashMap<String, usize>,
    names: Vec<String>,
    seconds: Vec<Vec<Option<u32>>>,
    next: Vec<Vec<Option<usize>>>,
}

impl TravelGraph {
    pub fn new(world: &World) -> Self {
        let names: Vec<String> = world.places.iter().map(|p| p.name.clone()).collect();
        let index: HashMap<String, usize> = names
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), i))
            .collect();
        let n = names.len();
        let mut seconds = vec![vec![None; n]; n];
        let mut next = vec![vec![None; n]; n];
        for i in 0..n {
            seconds[i][i] = Some(0);
            next[i][i] = Some(i);
        }
        for edge in &world.edges {
            let (Some(&a), Some(&b)) = (index.get(&edge.a), index.get(&edge.b)) else {
                continue;
            };
            if seconds[a][b].is_none_or(|current| edge.seconds < current) {
                seconds[a][b] = Some(edge.seconds);
                seconds[b][a] = Some(edge.seconds);
                next[a][b] = Some(b);
                next[b][a] = Some(a);
            }
        }
        for k in 0..n {
            for i in 0..n {
                for j in 0..n {
                    if let (Some(first), Some(second)) = (seconds[i][k], seconds[k][j])
                        && seconds[i][j].is_none_or(|current| first + second < current)
                    {
                        seconds[i][j] = Some(first + second);
                        next[i][j] = next[i][k];
                    }
                }
            }
        }
        Self {
            index,
            names,
            seconds,
            next,
        }
    }

    pub fn shortest(&self, from: &str, to: &str) -> Option<(u32, Vec<String>)> {
        let (&a, &b) = (self.index.get(from)?, self.index.get(to)?);
        let total = self.seconds[a][b]?;
        let mut path = vec![self.names[a].clone()];
        let mut current = a;
        while current != b {
            current = self.next[current][b]?;
            path.push(self.names[current].clone());
        }
        Some((total, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_action_phase_follows_the_vote_once() {
        let (phases, action) = parse_phases("調査(2 トークン)→ 議論 10 分 → 投票 → アクション").unwrap();
        assert!(action);
        assert_eq!(phases.last(), Some(&Phase::Vote));
        assert!(!parse_phases("調査(2 トークン)→ 議論 10 分 → 投票").unwrap().1);
        for bad in [
            "アクション → 調査(2 トークン)→ 投票",
            "調査(2 トークン)→ アクション → 投票",
            "調査(2 トークン)→ 議論 10 分 → アクション",
            "調査(2 トークン)→ 投票 → アクション → アクション",
        ] {
            assert!(parse_phases(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn success_conditions_have_three_forms() {
        assert_eq!(parse_success("対象よりパワーが高い"), Ok(Success::Outpower));
        assert_eq!(parse_success("パワーが 3 以上"), Ok(Success::PowerAtLeast(3)));
        assert_eq!(parse_success("パワーが3以上"), Ok(Success::PowerAtLeast(3)));
        assert_eq!(parse_success("対象を正しく選ぶ"), Ok(Success::RightChoice));
        for bad in ["", "対象より強い", "パワーが 以上", "パワーが -1 以上", "パワーが 3"] {
            assert!(parse_success(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_card_power_is_a_positive_integer() {
        assert_eq!(parse_card_power(""), Ok(0));
        assert_eq!(parse_card_power("+2"), Ok(2));
        assert_eq!(parse_card_power("3"), Ok(3));
        for bad in ["0", "+0", "-1", "強い", "+1.5"] {
            assert!(parse_card_power(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_person_power_may_be_blank_or_zero() {
        assert_eq!(parse_power(""), Ok(0));
        assert_eq!(parse_power("0"), Ok(0));
        assert_eq!(parse_power("4"), Ok(4));
        assert!(parse_power("-1").is_err());
        assert!(parse_power("強い").is_err());
    }
}
