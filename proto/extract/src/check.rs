use crate::rules::{format_day_minutes, format_day_span};
use crate::scenario::{TIMELINE_FILE, TimelineRow, TravelGraph, Witness, World};
use std::collections::HashMap;

const MINUTE_ROUNDING_SLACK_SECONDS: u32 = 59;
pub const APPROX_TOLERANCE_MINUTES: u32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    #[default]
    Error,
    Warning,
    Info,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }

    fn color(self) -> &'static str {
        match self {
            Severity::Error => "1;31",
            Severity::Warning => "1;33",
            Severity::Info => "1;36",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Related {
    pub file: String,
    pub line: usize,
    pub mark: String,
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub file: String,
    pub line: usize,
    pub message: String,
    pub notes: Vec<String>,
    pub mark: String,
    pub label: String,
    pub related: Vec<Related>,
    pub help: Vec<String>,
}

#[derive(Default)]
pub struct Sources {
    files: HashMap<String, Vec<String>>,
}

impl Sources {
    pub fn insert(&mut self, file: &str, lines: Vec<String>) {
        self.files.insert(file.to_string(), lines);
    }

    pub fn lines(&self, file: &str) -> Option<&Vec<String>> {
        self.files.get(file)
    }
}

const GUTTER_COLOR: &str = "1;34";
const BOLD: &str = "1";

pub fn display_width(text: &str) -> usize {
    text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn paint(color: bool, code: &str, text: &str) -> String {
    match color {
        true => format!("\x1b[{code}m{text}\x1b[0m"),
        false => text.to_string(),
    }
}

fn underline(text: &str, mark: &str) -> (usize, usize, usize) {
    let found = match mark.is_empty() {
        true => None,
        false => text.find(mark),
    };
    let (start, marked) = match found {
        Some(start) => (start, mark),
        None => {
            let start = text.len() - text.trim_start().len();
            (start, text.trim())
        }
    };
    (
        text[..start].chars().count() + 1,
        display_width(&text[..start]),
        display_width(marked).max(1),
    )
}

struct Snippet<'a> {
    file: &'a str,
    line: usize,
    mark: &'a str,
    label: &'a str,
    arrow: &'a str,
    pointer: char,
    pointer_color: &'a str,
}

fn push_snippet(out: &mut String, snippet: &Snippet, sources: &Sources, gutter: usize, color: bool) {
    let pad = " ".repeat(gutter);
    let bar = paint(color, GUTTER_COLOR, "|");
    let text = sources
        .lines(snippet.file)
        .and_then(|lines| lines.get(snippet.line.wrapping_sub(1)));
    let column = text.map(|text| underline(text, snippet.mark));
    let position = match column {
        Some((column, _, _)) => format!("{}:{}:{column}", snippet.file, snippet.line),
        None => format!("{}:{}", snippet.file, snippet.line),
    };
    out.push_str(&format!(
        "{pad}{} {position}\n",
        paint(color, GUTTER_COLOR, snippet.arrow)
    ));
    let (Some(text), Some((_, offset, width))) = (text, column) else {
        return;
    };
    let number = paint(color, GUTTER_COLOR, &format!("{:>gutter$}", snippet.line));
    let pointers = snippet.pointer.to_string().repeat(width);
    let marker = match snippet.label.is_empty() {
        true => pointers,
        false => format!("{pointers} {}", snippet.label),
    };
    out.push_str(&format!("{pad} {bar}\n{number} {bar} {text}\n"));
    out.push_str(&format!(
        "{pad} {bar} {}{}\n",
        " ".repeat(offset),
        paint(color, snippet.pointer_color, &marker)
    ));
}

fn push_remark(out: &mut String, kind: &str, text: &str, gutter: usize, color: bool) {
    let pad = " ".repeat(gutter);
    let head = format!("{pad} {} {}: ", paint(color, GUTTER_COLOR, "="), paint(color, BOLD, kind));
    let indent = " ".repeat(gutter + kind.len() + 5);
    for (index, line) in text.lines().enumerate() {
        match index {
            0 => out.push_str(&format!("{head}{line}\n")),
            _ => out.push_str(&format!("{indent}{line}\n")),
        }
    }
}

pub fn render_with(diagnostic: &Diagnostic, sources: &Sources, color: bool) -> String {
    let gutter = diagnostic
        .related
        .iter()
        .map(|related| related.line)
        .chain([diagnostic.line])
        .max()
        .unwrap_or(0)
        .to_string()
        .len();
    let head = format!("{}[{}]", diagnostic.severity.label(), diagnostic.code);
    let mut out = format!(
        "{}{}\n",
        paint(color, diagnostic.severity.color(), &head),
        paint(color, BOLD, &format!(": {}", diagnostic.message))
    );
    push_snippet(
        &mut out,
        &Snippet {
            file: &diagnostic.file,
            line: diagnostic.line,
            mark: &diagnostic.mark,
            label: &diagnostic.label,
            arrow: "-->",
            pointer: '^',
            pointer_color: diagnostic.severity.color(),
        },
        sources,
        gutter,
        color,
    );
    for related in &diagnostic.related {
        push_snippet(
            &mut out,
            &Snippet {
                file: &related.file,
                line: related.line,
                mark: &related.mark,
                label: &related.label,
                arrow: ":::",
                pointer: '-',
                pointer_color: GUTTER_COLOR,
            },
            sources,
            gutter,
            color,
        );
    }
    if !diagnostic.notes.is_empty() || !diagnostic.help.is_empty() {
        out.push_str(&format!("{} {}\n", " ".repeat(gutter), paint(color, GUTTER_COLOR, "|")));
    }
    for note in &diagnostic.notes {
        push_remark(&mut out, "note", note, gutter, color);
    }
    for help in &diagnostic.help {
        push_remark(&mut out, "help", help, gutter, color);
    }
    out
}

pub fn render(diagnostic: &Diagnostic, sources: &Sources) -> String {
    render_with(diagnostic, sources, false)
}

pub fn summary(diagnostics: &[Diagnostic], color: bool) -> String {
    let count = |severity: Severity| diagnostics.iter().filter(|d| d.severity == severity).count();
    let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
    match (errors, warnings) {
        (0, 0) => "検査を通過した。エラーも警告もない".to_string(),
        (0, _) => format!(
            "{}: 検査を通過した。警告が {warnings} 件ある",
            paint(color, Severity::Warning.color(), "warning")
        ),
        _ => format!(
            "{}: 検査に失敗した。エラーが {errors} 件、警告が {warnings} 件ある",
            paint(color, Severity::Error.color(), "error")
        ),
    }
}

#[derive(Clone, Debug)]
pub struct Presence {
    pub file: String,
    pub line: usize,
    pub sentence: String,
    pub who: Vec<String>,
    pub place: String,
    pub start: u32,
    pub end: u32,
    pub approx: Approx,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Prose,
    Footnote(String),
    HandoutTable,
}

pub struct Knowledge {
    pub knower: String,
    pub line: usize,
    pub text: String,
    pub who: String,
    pub place: String,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Approx {
    Exact,
    Around,
    After,
}

impl Presence {
    pub fn time_text(&self) -> String {
        let core = format_day_span(self.start, self.end);
        match self.approx {
            Approx::Exact => core,
            Approx::Around => format!("{core}ごろ"),
            Approx::After => format!("{core}すぎ"),
        }
    }

    pub fn window(&self) -> (u32, u32) {
        let (early, late) = match self.approx {
            Approx::Exact => (0, 0),
            Approx::Around => (APPROX_TOLERANCE_MINUTES, APPROX_TOLERANCE_MINUTES),
            Approx::After => (0, APPROX_TOLERANCE_MINUTES),
        };
        (self.start.saturating_sub(early), self.end + late)
    }

    pub fn supported_by(&self, row: &TimelineRow) -> bool {
        let (from, to) = self.window();
        row.place == self.place && row.start <= to && from <= row.end
    }

    fn contradicted_by(&self, row: &TimelineRow) -> bool {
        if row.place == self.place {
            return false;
        }
        if self.start == self.end {
            row.start <= self.start && self.start <= row.end
        } else {
            row.start.max(self.start) < row.end.min(self.end)
        }
    }
}

pub fn row_ref(row: &TimelineRow) -> String {
    format!(
        "{TIMELINE_FILE}:{} では {} は {} に {} にいる",
        row.line,
        row.person,
        row.time_text(),
        row.place
    )
}

fn error(code: &'static str, line: usize, message: String, notes: Vec<String>) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code,
        file: TIMELINE_FILE.to_string(),
        line,
        message,
        notes,
        ..Default::default()
    }
}

fn rows_of<'a>(rows: &'a [TimelineRow], person: &str) -> Vec<&'a TimelineRow> {
    let mut own: Vec<&TimelineRow> = rows.iter().filter(|r| r.person == person).collect();
    own.sort_by_key(|r| (r.start, r.end, r.line));
    own
}

fn persons_in(rows: &[TimelineRow]) -> Vec<String> {
    let mut persons: Vec<String> = Vec::new();
    for row in rows {
        if !persons.contains(&row.person) {
            persons.push(row.person.clone());
        }
    }
    persons
}

fn overlap(a: &TimelineRow, b: &TimelineRow) -> Option<(u32, u32)> {
    let from = a.start.max(b.start);
    let to = a.end.min(b.end);
    let both_points = a.start == a.end && b.start == b.end;
    let point_inside = |point: &TimelineRow, range: &TimelineRow| {
        point.start == point.end && range.start < point.start && point.start < range.end
    };
    if from < to || (from == to && (both_points || point_inside(a, b) || point_inside(b, a))) {
        Some((from, to))
    } else {
        None
    }
}

pub fn check_two_places(rows: &[TimelineRow]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for person in persons_in(rows) {
        let own = rows_of(rows, &person);
        for (index, first) in own.iter().enumerate() {
            for second in &own[index + 1..] {
                if first.place == second.place {
                    continue;
                }
                let Some((from, to)) = overlap(first, second) else {
                    continue;
                };
                let span = format_day_span(from, to);
                diagnostics.push(error(
                    "two-places",
                    second.line,
                    format!(
                        "{person} が {span} に {} と {} の両方にいる",
                        first.place, second.place
                    ),
                    vec![row_ref(first)],
                ));
            }
        }
    }
    diagnostics
}

pub fn check_travel(rows: &[TimelineRow], graph: &TravelGraph) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for person in persons_in(rows) {
        let own = rows_of(rows, &person);
        for pair in own.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from.place == to.place || to.start < from.end {
                continue;
            }
            let Some((needed, path)) = graph.shortest(&from.place, &to.place) else {
                diagnostics.push(error(
                    "no-route",
                    to.line,
                    format!(
                        "{person} が {} から {} へ移動しているが、flowchart に道がない",
                        from.place, to.place
                    ),
                    vec![row_ref(from)],
                ));
                continue;
            };
            let available = (to.start - from.end) * 60;
            if needed > available + MINUTE_ROUNDING_SLACK_SECONDS {
                diagnostics.push(error(
                    "travel-time",
                    to.line,
                    format!(
                        "{person} は {} から {} まで {needed} 秒かかるが、行動表では {} 分しか空いていない",
                        from.place,
                        to.place,
                        (to.start - from.end)
                    ),
                    vec![
                        row_ref(from),
                        format!("最短の道: {}", path.join(" → ")),
                        format!(
                            "時刻は分の単位なので、{MINUTE_ROUNDING_SLACK_SECONDS} 秒までの不足は見逃している"
                        ),
                    ],
                ));
            }
        }
    }
    diagnostics
}

pub fn check_dead(rows: &[TimelineRow]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for death in rows.iter().filter(|r| r.death) {
        for row in rows {
            if row.person != death.person || row.line == death.line || row.end <= death.start {
                continue;
            }
            let crossing = row.start <= death.start;
            let mut diagnostic = error(
                "dead-person",
                row.line,
                if crossing {
                    format!(
                        "{} の {} の行が、{} の死亡の時刻をまたいでいる",
                        death.person,
                        row.time_text(),
                        format_day_minutes(death.start)
                    )
                } else {
                    format!(
                        "{} は死亡したあとの {} に {} にいて、出来事に加わっている",
                        death.person,
                        row.time_text(),
                        row.place
                    )
                },
                vec![format!(
                    "{TIMELINE_FILE}:{} で {} は {} に死亡している",
                    death.line,
                    death.person,
                    format_day_minutes(death.start)
                )],
            );
            if crossing {
                diagnostic.help.push("行を死亡の時刻で区切る".to_string());
            }
            diagnostics.push(diagnostic);
        }
    }
    diagnostics
}

pub fn check_witnesses(
    witnesses: &[Witness],
    rows: &[TimelineRow],
    world: &World,
) -> (Vec<Diagnostic>, Vec<Knowledge>) {
    let mut diagnostics = Vec::new();
    let mut knowledge = Vec::new();
    let present = |person: &str, place: &str, start: u32, end: u32| {
        rows.iter().any(|row| {
            row.person == person && row.place == place && row.start <= end && start <= row.end
        })
    };
    let elsewhere = |person: &str, start: u32, end: u32| -> Vec<String> {
        rows.iter()
            .filter(|row| row.person == person && row.start <= end && start <= row.end)
            .map(row_ref)
            .collect()
    };
    for witness in witnesses {
        let span = format_day_span(witness.start, witness.end);
        let mut ok = true;
        if !present(&witness.viewer, &witness.from, witness.start, witness.end) {
            ok = false;
            let mut notes = elsewhere(&witness.viewer, witness.start, witness.end);
            if notes.is_empty() {
                notes.push(format!(
                    "{} がその時刻に {} にいる行を行動表に書く",
                    witness.viewer, witness.from
                ));
            }
            diagnostics.push(error(
                "witness-not-there",
                witness.line,
                format!(
                    "目撃「{}」: 見た人の {} が {span} に {} にいる行がない",
                    witness.text, witness.viewer, witness.from
                ),
                notes,
            ));
        }
        if let Some(seen) = &witness.seen
            && !present(seen, &witness.seen_place, witness.start, witness.end)
        {
            ok = false;
            diagnostics.push(error(
                "witness-nothing-to-see",
                witness.line,
                format!(
                    "目撃「{}」: 見られた {seen} が {span} に {} にいる行がない",
                    witness.text, witness.seen_place
                ),
                elsewhere(seen, witness.start, witness.end),
            ));
        }
        if !world.in_sight(&witness.from, &witness.seen_place) {
            ok = false;
            diagnostics.push(error(
                "witness-no-sight",
                witness.line,
                format!(
                    "目撃「{}」: {} から {} は見えない",
                    witness.text, witness.from, witness.seen_place
                ),
                vec![
                    "見えるのは、同じ場所か、flowchart で線 1 本でつながった場所だけ".to_string(),
                    "窓などで見えるだけの場所は、flowchart に点線「A -.-|窓| B」で書く".to_string(),
                ],
            ));
        }
        if let (true, Some(seen)) = (ok, &witness.seen) {
            knowledge.push(Knowledge {
                knower: witness.viewer.clone(),
                line: witness.line,
                text: witness.text.clone(),
                who: seen.clone(),
                place: witness.seen_place.clone(),
                start: witness.start,
                end: witness.end,
            });
        }
    }
    (diagnostics, knowledge)
}

pub fn check_presences(presences: &[Presence], rows: &[TimelineRow]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for presence in presences {
        let mut table_conflicts = Vec::new();
        let mut table_people = Vec::new();
        for person in &presence.who {
            let own = rows_of(rows, person);
            let supported = own.iter().any(|row| presence.supported_by(row));
            let conflicts: Vec<&&TimelineRow> = own
                .iter()
                .filter(|row| presence.contradicted_by(row))
                .collect();
            let is_range = presence.start != presence.end;
            let (source, code) = match &presence.origin {
                Origin::Footnote(label) => (format!("脚注 [^{label}]"), "contradicts-timeline"),
                Origin::Prose => ("地の文".to_string(), "contradicts-timeline"),
                Origin::HandoutTable => ("ハンドアウトの表".to_string(), "handout-table-mismatch"),
            };
            let claim = format!(
                "{source}は「{person} は {} に {} にいた」と読める",
                presence.time_text(),
                presence.place
            );
            if !conflicts.is_empty() && (!supported || is_range) {
                if presence.origin == Origin::HandoutTable {
                    table_people.push(person.clone());
                    table_conflicts.extend(conflicts.into_iter().map(|row| Related {
                        file: TIMELINE_FILE.to_string(),
                        line: row.line,
                        mark: String::new(),
                        label: format!("{person} は {} に {} にいる", row.time_text(), row.place),
                    }));
                } else {
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code,
                        file: presence.file.clone(),
                        line: presence.line,
                        message: format!("{claim}が、行動表と食い違う"),
                        notes: conflicts.iter().map(|row| row_ref(row)).collect(),
                        ..Default::default()
                    });
                }
            } else if !supported {
                diagnostics.push(Diagnostic {
                    severity: Severity::Info,
                    code: "not-in-timeline",
                    file: presence.file.clone(),
                    line: presence.line,
                    message: format!(
                        "{claim}が、行動表に {person} のその時刻の行がない(照合できない)"
                    ),
                    notes: Vec::new(),
                    ..Default::default()
                });
            }
        }
        if !table_conflicts.is_empty() {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "handout-table-mismatch",
                file: presence.file.clone(),
                line: presence.line,
                message: format!(
                    "ハンドアウトの表は「{} は {} に {} にいた」と読めるが、行動表と食い違う",
                    table_people.join("・"),
                    presence.time_text(),
                    presence.place
                ),
                related: table_conflicts,
                ..Default::default()
            });
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(person: &str, line: usize, start: u32, end: u32, place: &str, death: bool) -> TimelineRow {
        TimelineRow {
            person: person.to_string(),
            line,
            start,
            end,
            place: place.to_string(),
            death,
        }
    }

    #[test]
    fn dead_person_reports_a_row_crossing_the_death_time() {
        let rows = vec![
            row("犯人", 2, 1300, 1300, "書斎", true),
            row("犯人", 3, 1290, 1320, "廊下", false),
        ];
        let diagnostics = check_dead(&rows);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "dead-person");
        assert!(diagnostics[0].message.contains("死亡の時刻をまたいでいる"));
        assert!(diagnostics[0].help.iter().any(|help| help.contains("死亡の時刻で区切る")));
    }

    #[test]
    fn handout_table_mismatch_is_grouped_per_row() {
        let presence = Presence {
            file: "handouts/犯人.md".to_string(),
            line: 8,
            sentence: "二人でいた".to_string(),
            who: vec!["犯人".to_string(), "探偵".to_string()],
            place: "書斎".to_string(),
            start: 1200,
            end: 1230,
            approx: Approx::Exact,
            origin: Origin::HandoutTable,
        };
        let rows = vec![
            row("犯人", 2, 1200, 1230, "廊下", false),
            row("探偵", 3, 1200, 1230, "厨房", false),
        ];
        let diagnostics = check_presences(&[presence], &rows);
        assert_eq!(diagnostics.iter().filter(|d| d.code == "handout-table-mismatch").count(), 1);
        assert_eq!(diagnostics[0].related.len(), 2);
    }
}
