use crate::analyzer::Analyzer;
use crate::check::{
    self, Approx, Diagnostic, Knowledge, Origin, Presence, Severity, Sources, display_width,
};
use crate::endings;
use crate::entities::Entities;
use crate::judge::Judge;
use crate::knows::{self, Marked};
use crate::md;
use crate::play;
use crate::prose::{self, Handout};
use crate::rules::{Analysis, Extractor, TimeInfo, format_day_minutes, format_day_span, interval};
use crate::scenario::{
    self, Event, HandoutTable, Loader, Secret, TIMELINE_FILE, TableStat, TimelineRow, TravelGraph,
    Witness, World,
};
use crate::timeline;
use crate::truth;
use crate::verify;
use std::error::Error;
use std::fs;
use std::io::IsTerminal;
use std::path::Path;

const PROSE_DIRS: &[&str] = &["handouts", "texts"];
const MINUTES_PER_DAY: u32 = 24 * 60;
const MAX_TABLE_WIDTH: usize = 76;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Read,
    Covered,
    Warning,
    OutOfScope,
}

const CLASSES: [Class; 4] = [Class::Read, Class::Covered, Class::Warning, Class::OutOfScope];

struct Reading {
    who: Vec<String>,
    place: String,
    start: u32,
    end: u32,
    approx: Approx,
    inherited: bool,
}

struct Known {
    who: Vec<String>,
    place: String,
    start: u32,
    end: u32,
    label: String,
}

struct Partial {
    persons: Vec<String>,
    place: Option<String>,
    time: Option<(u32, u32, Approx)>,
    reason: String,
}

struct SentenceResult {
    line: usize,
    text: String,
    class: Class,
    reason: Option<String>,
    covered_by: Option<String>,
    by_footnote: bool,
    reading: Option<Reading>,
}

struct FootnoteResult {
    label: String,
    line: usize,
    text: String,
    sentence_line: Option<usize>,
    sentence: Option<String>,
    error: Option<String>,
}

struct FileResult {
    file: String,
    owner: Option<String>,
    audience: Option<String>,
    sentences: Vec<SentenceResult>,
    footnotes: Vec<FootnoteResult>,
    presences: Vec<Presence>,
    tables: Vec<HandoutTable>,
    marks: Vec<Marked>,
}

struct Inheritable {
    paragraph: usize,
    time: TimeInfo,
    several: bool,
    placed: Vec<String>,
}

enum Verdict {
    Read(Reading),
    Partial(Partial),
    OutOfScope,
}

fn window(start: u32, end: u32, approx: Approx) -> (u32, u32) {
    let (early, late) = match approx {
        Approx::Exact => (0, 0),
        Approx::Around => (check::APPROX_TOLERANCE_MINUTES, check::APPROX_TOLERANCE_MINUTES),
        Approx::After => (0, check::APPROX_TOLERANCE_MINUTES),
    };
    (start.saturating_sub(early), end + late)
}

fn clock_of(time: &Option<TimeInfo>, analysis: &Analysis) -> Option<(u32, u32, Approx)> {
    let info = time.as_ref()?;
    let (start, end) = interval(info.value?, analysis.chosen.as_ref().map(|c| c.motion));
    let (start, end) = match (start, end) {
        (Some(start), Some(end)) => (start, end),
        (Some(at), None) | (None, Some(at)) => (at, at),
        (None, None) => return None,
    };
    let approx = match (info.approx, info.approx_after) {
        (false, _) => Approx::Exact,
        (true, false) => Approx::Around,
        (true, true) => Approx::After,
    };
    (start <= end).then_some((start, end, approx))
}

fn named(persons: &[String]) -> Vec<String> {
    persons.iter().filter(|p| !p.is_empty()).cloned().collect()
}

fn classify(analysis: &Analysis, owner: Option<&str>, previous: Option<&Inheritable>) -> Verdict {
    if analysis.dialogue {
        return Verdict::OutOfScope;
    }
    let subjects = named(&analysis.subjects);
    let actors: Vec<String> = if subjects.is_empty() {
        owner.map(|o| o.to_string()).into_iter().collect()
    } else {
        subjects.clone()
    };
    let mut who = actors.clone();
    for companion in named(&analysis.companions) {
        if !who.contains(&companion) {
            who.push(companion);
        }
    }
    let own_clock = clock_of(&analysis.time, analysis);
    let mentions_something =
        analysis.person_mentioned || analysis.place_mentioned || analysis.motion_verb_mentioned;
    let inherited_clock = match previous {
        Some(previous) if analysis.time.is_none() && mentions_something && !previous.several => {
            clock_of(&Some(previous.time.clone()), analysis)
        }
        _ => None,
    };
    let place = analysis.chosen.as_ref().map(|c| c.place.clone());
    let partial = |persons: Vec<String>,
                   place: Option<String>,
                   time: Option<(u32, u32, Approx)>,
                   reason: String| {
        Verdict::Partial(Partial {
            persons,
            place,
            time,
            reason,
        })
    };
    match (place, own_clock.or(inherited_clock)) {
        (Some(place), Some(clock)) if actors.is_empty() => partial(
            Vec::new(),
            Some(place),
            Some(clock),
            "場所と時刻は読めたが、誰のことかが文に書かれていない".to_string(),
        ),
        (Some(place), Some((start, end, approx))) => Verdict::Read(Reading {
            who,
            place,
            start,
            end,
            approx,
            inherited: own_clock.is_none(),
        }),
        (Some(place), None) if !actors.is_empty() => {
            let reason = if previous.is_some_and(|previous| previous.several) {
                format!("場所({place})は読めたが、直前の文に時刻が複数あるので、どれも引き継がない")
            } else {
                format!("場所({place})は読めたが、時刻が分からない")
            };
            partial(actors, Some(place), None, reason)
        }
        (None, Some(clock)) if own_clock.is_some() && !actors.is_empty() => partial(
            actors,
            None,
            Some(clock),
            format!(
                "時刻({})は読めたが、場所が分からない",
                format_day_minutes(clock.0)
            ),
        ),
        (None, Some(clock)) if own_clock.is_none() => {
            let placed = previous.map(|p| p.placed.as_slice()).unwrap_or(&[]);
            let unplaced: Vec<String> = subjects
                .iter()
                .filter(|s| !placed.contains(s))
                .cloned()
                .collect();
            if unplaced.is_empty() {
                return Verdict::OutOfScope;
            }
            let reason = format!(
                "直前の文の時刻({})を引き継いだが、{} がどこにいたかが分からない",
                format_day_minutes(clock.0),
                unplaced.join("・")
            );
            partial(unplaced, None, Some(clock), reason)
        }
        _ => Verdict::OutOfScope,
    }
}

fn compatible<'a>(partial: &Partial, known: &'a [Known]) -> Option<&'a Known> {
    known.iter().find(|row| {
        let persons = partial.persons.iter().all(|p| row.who.contains(p));
        let place = partial.place.as_ref().is_none_or(|p| *p == row.place);
        let time = partial.time.is_none_or(|(start, end, approx)| {
            let (from, to) = window(start, end, approx);
            row.start <= to && from <= row.end
        });
        persons && place && time
    })
}

fn footnote_reading(analysis: &Analysis) -> Result<Reading, String> {
    let subjects = named(&analysis.subjects);
    let mut missing = Vec::new();
    if subjects.is_empty() {
        missing.push("主語(登場人物の名前 + は/が)");
    }
    if analysis.chosen.is_none() {
        missing.push("場所(登録された場所 + で/に と動詞)");
    }
    let clock = clock_of(&analysis.time, analysis);
    if clock.is_none() {
        missing.push("時刻(N時M分。日付は N日目の)");
    }
    if !missing.is_empty() {
        let mut message = format!("脚注から {} を読み取れない", missing.join(" と "));
        if !analysis.notes.is_empty() {
            message.push_str(&format!("({})", analysis.notes.join("; ")));
        }
        return Err(message);
    }
    let (start, end, approx) = clock.unwrap();
    let mut who = subjects;
    for companion in named(&analysis.companions) {
        if !who.contains(&companion) {
            who.push(companion);
        }
    }
    Ok(Reading {
        who,
        place: analysis.chosen.as_ref().unwrap().place.clone(),
        start,
        end,
        approx,
        inherited: false,
    })
}

fn presence(file: &str, line: usize, sentence: &str, reading: &Reading, origin: Origin) -> Presence {
    Presence {
        file: file.to_string(),
        line,
        sentence: sentence.to_string(),
        who: reading.who.clone(),
        place: reading.place.clone(),
        start: reading.start,
        end: reading.end,
        approx: reading.approx,
        origin,
    }
}

fn process_file(
    file: &str,
    handout: &Handout,
    owner: Option<&str>,
    known: &[Known],
    extractor: &Extractor,
    secrets: &[Secret],
    entities: &Entities,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<FileResult, Box<dyn Error>> {
    let viewpoint = owner.unwrap_or("");
    let mut marks = Vec::new();
    let mut sentences = Vec::new();
    let mut presences = Vec::new();
    let mut footnotes: Vec<FootnoteResult> = handout
        .footnotes
        .iter()
        .map(|definition| FootnoteResult {
            label: definition.label.clone(),
            line: definition.line,
            text: definition.text.clone(),
            sentence_line: None,
            sentence: None,
            error: None,
        })
        .collect();
    let mut previous: Option<Inheritable> = None;
    for sentence in &handout.sentences {
        let analysis = extractor.analyze(&sentence.text, viewpoint)?;
        let inheritable = previous
            .as_ref()
            .filter(|p| p.paragraph == sentence.paragraph);
        let verdict = classify(&analysis, owner, inheritable);
        previous = analysis.time.clone().map(|time| Inheritable {
            paragraph: sentence.paragraph,
            time,
            several: analysis.several_clocks,
            placed: match &verdict {
                Verdict::Read(reading) => reading.who.clone(),
                _ => Vec::new(),
            },
        });
        let mut by_footnote = false;
        for label in &sentence.oracle_labels {
            let Some(index) = footnotes.iter().position(|f| f.label == *label) else {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "footnote-undefined",
                    file: file.to_string(),
                    line: sentence.line,
                    message: format!("脚注 [^{label}] の定義がない"),
                    notes: Vec::new(),
                    ..Default::default()
                });
                continue;
            };
            let definition = &handout.footnotes[index];
            let footnote = &mut footnotes[index];
            footnote.sentence_line = Some(sentence.line);
            footnote.sentence = Some(sentence.text.clone());
            if definition.section != sentence.section {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "footnote-outside-section",
                    file: file.to_string(),
                    line: footnote.line,
                    message: format!(
                        "脚注 [^{label}] の定義が、参照している文({}行目)と別の節にある",
                        sentence.line
                    ),
                    notes: vec![
                        "定義は、参照した節の終わり(次の見出しの直前)に置く".to_string(),
                    ],
                    ..Default::default()
                });
            }
            if let Some(parsed) =
                knows::parse_mark(&footnote.text, &sentence.text, secrets, entities)
            {
                match parsed {
                    Ok(found) => {
                        let covered: Vec<&prose::Sentence> =
                            match found.iter().any(knows::Mark::covers_paragraph) {
                                true => handout
                                    .sentences
                                    .iter()
                                    .filter(|other| other.paragraph == sentence.paragraph)
                                    .collect(),
                                false => vec![sentence],
                            };
                        for target in covered {
                            marks.extend(found.iter().map(|mark| Marked {
                                line: target.line,
                                footnote_line: footnote.line,
                                label: label.clone(),
                                sentence: target.text.clone(),
                                mark: mark.clone(),
                            }));
                        }
                    }
                    Err(message) => {
                        footnote.error = Some(message.clone());
                        diagnostics.push(Diagnostic {
                            severity: Severity::Error,
                            code: "mark-unreadable",
                            file: file.to_string(),
                            line: footnote.line,
                            message,
                            notes: vec![
                                format!("例: 「{}」", knows::TELLS_EXAMPLE),
                                format!("例: 「{}」", knows::DENIES_EXAMPLE),
                                format!("例: 「{}」", knows::DENIES_MANY_EXAMPLE),
                            ],
                            ..Default::default()
                        });
                    }
                }
                continue;
            }
            let parts = prose::split_text(&footnote.text, footnote.line);
            if parts.is_empty() {
                footnote.error = Some("脚注が空".to_string());
            }
            let mut readings = Vec::new();
            for part in &parts {
                match footnote_reading(&extractor.analyze(&part.text, viewpoint)?) {
                    Ok(reading) => readings.push(reading),
                    Err(message) => footnote.error = Some(message),
                }
            }
            if let Some(message) = &footnote.error {
                diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "footnote-unreadable",
                    file: file.to_string(),
                    line: footnote.line,
                    message: message.clone(),
                    notes: vec![
                        "例: 「白石冴は、1日目の21時10分ごろ、厨房にいた。」".to_string(),
                    ],
                    ..Default::default()
                });
                continue;
            }
            by_footnote = true;
            for reading in &readings {
                if let Some(previous) = previous.as_mut() {
                    previous.placed.extend(reading.who.iter().cloned());
                }
                presences.push(presence(
                    file,
                    footnote.line,
                    &footnote.text,
                    reading,
                    Origin::Footnote(label.clone()),
                ));
            }
        }
        let (mut class, mut reason, mut covered_by, mut reading) =
            (Class::OutOfScope, None, None, None);
        match verdict {
            Verdict::Read(found) => {
                presences.push(presence(
                    file,
                    sentence.line,
                    &sentence.text,
                    &found,
                    Origin::Prose,
                ));
                class = Class::Read;
                reading = Some(found);
            }
            Verdict::Partial(partial) => {
                reason = Some(partial.reason.clone());
                match compatible(&partial, known) {
                    Some(row) => {
                        class = Class::Covered;
                        covered_by = Some(row.label.clone());
                    }
                    None => class = Class::Warning,
                }
            }
            Verdict::OutOfScope => {}
        }
        if by_footnote {
            class = Class::Read;
        }
        if class == Class::Warning {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: "needs-footnote",
                file: file.to_string(),
                line: sentence.line,
                message: format!(
                    "{}。両立する行が表にもない",
                    reason.clone().unwrap_or_default()
                ),
                notes: vec![
                    format!("文: {}", sentence.text),
                    "表に行を足すか、この文に [^名前] を付けて、節の終わりに「[^名前]: 人物は、N日目のN時M分、場所にいた。」と書く"
                        .to_string(),
                ],
                ..Default::default()
            });
        }
        sentences.push(SentenceResult {
            line: sentence.line,
            text: sentence.text.clone(),
            class,
            reason,
            covered_by,
            by_footnote,
            reading,
        });
    }
    for footnote in footnotes.iter().filter(|f| f.sentence_line.is_none()) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "footnote-unused",
            file: file.to_string(),
            line: footnote.line,
            message: format!("脚注 [^{}] は本文のどこからも参照されていない", footnote.label),
            notes: Vec::new(),
            ..Default::default()
        });
    }
    Ok(FileResult {
        file: file.to_string(),
        owner: owner.map(|o| o.to_string()),
        audience: None,
        sentences,
        footnotes,
        presences,
        tables: Vec::new(),
        marks,
    })
}

struct Agreement {
    event: String,
    matched: bool,
}

fn compare_with_truth(
    truth_events: &[truth::Event],
    events: &[Event],
    day_offset: u32,
) -> (Vec<Agreement>, Vec<usize>) {
    let mut used = vec![false; events.len()];
    let mut agreements = Vec::new();
    for expected in truth_events {
        let start = expected.start + day_offset;
        let end = expected.end.unwrap_or(expected.start) + day_offset;
        let mut who: Vec<&String> = expected.who.iter().collect();
        who.sort();
        let found = events.iter().position(|event| {
            let mut present: Vec<&String> = event.who.iter().collect();
            present.sort();
            event.start == start
                && event.end == end
                && event.place == expected.place
                && present == who
                && event.dead == expected.death
        });
        if let Some(index) = found {
            used[index] = true;
        }
        agreements.push(Agreement {
            event: expected.name.clone(),
            matched: found.is_some(),
        });
    }
    let extra = (0..events.len()).filter(|i| !used[*i]).collect();
    (agreements, extra)
}

struct Coverage {
    owner: String,
    row: TimelineRow,
    table: Option<usize>,
    prose: Option<String>,
}

fn coverage(files: &[FileResult], rows: &[TimelineRow]) -> Vec<Coverage> {
    let mut result = Vec::new();
    for file in files {
        let Some(owner) = &file.owner else { continue };
        for row in rows.iter().filter(|r| r.person == *owner) {
            let table = file
                .tables
                .iter()
                .flat_map(|t| t.rows.iter())
                .find(|h| h.place == row.place && h.start <= row.end && row.start <= h.end)
                .map(|h| h.line);
            let prose = file
                .presences
                .iter()
                .find(|p| {
                    p.origin != Origin::HandoutTable && p.who.contains(owner) && p.supported_by(row)
                })
                .map(|p| match &p.origin {
                    Origin::Footnote(label) => format!("{}行目 脚注 [^{label}]", p.line),
                    _ => format!("{}行目「{}」", p.line, p.sentence),
                });
            result.push(Coverage {
                owner: owner.clone(),
                row: row.clone(),
                table,
                prose,
            });
        }
    }
    result
}

fn has_html_tag(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    chars.iter().enumerate().any(|(i, c)| {
        *c == '<'
            && chars
                .get(i + 1)
                .is_some_and(|next| next.is_ascii_alphabetic() || *next == '/')
            && chars[i + 1..].contains(&'>')
    })
}

fn lint_layout(file: &str, lines: &[String], diagnostics: &mut Vec<Diagnostic>) {
    for (index, line) in lines.iter().enumerate() {
        if has_html_tag(line) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: "html-in-prose",
                file: file.to_string(),
                line: index + 1,
                message: "HTML のタグがある。印刷用の出力では Markdown だけを使う".to_string(),
                notes: Vec::new(),
                ..Default::default()
            });
        }
        if line.trim_start().starts_with('|') {
            let cells = md::split_cells(line);
            let width: usize =
                cells.iter().map(|c| display_width(c)).sum::<usize>() + 3 * cells.len() + 1;
            if width > MAX_TABLE_WIDTH {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "table-too-wide",
                    file: file.to_string(),
                    line: index + 1,
                    message: format!(
                        "表の行が半角 {width} 字ぶんある。紙の幅の目安(半角 {MAX_TABLE_WIDTH} 字)を超える"
                    ),
                    notes: Vec::new(),
                    ..Default::default()
                });
            }
        }
    }
}

pub fn strip_metadata(source: &str) -> String {
    let mut lines: Vec<&str> = source.lines().collect();
    if lines.first().map(|l| l.trim()) == Some("---")
        && let Some(close) = lines.iter().skip(1).position(|l| l.trim() == "---")
    {
        lines.drain(..close + 2);
    }
    let mut kept: Vec<String> = Vec::new();
    for line in lines {
        if prose::footnote_definition(line.trim(), 0).is_some() {
            continue;
        }
        if !line.contains("[^") {
            kept.push(line.to_string());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut out = String::new();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '['
                && chars.get(i + 1) == Some(&'^')
                && let Some(close) = chars[i + 2..].iter().position(|c| *c == ']')
            {
                let trimmed = out.trim_end().len();
                out.truncate(trimmed);
                i += close + 3;
                continue;
            }
            out.push(chars[i]);
            i += 1;
        }
        kept.push(out.trim_end().to_string());
    }
    let mut result: Vec<String> = Vec::new();
    for line in kept {
        let blank = line.trim().is_empty();
        if blank && result.last().is_none_or(|last| last.trim().is_empty()) {
            continue;
        }
        result.push(line);
    }
    while result.last().is_some_and(|last| last.trim().is_empty()) {
        result.pop();
    }
    let mut text = result.join("\n");
    text.push('\n');
    text
}

fn prose_files(scenario_dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for dir in PROSE_DIRS {
        let Ok(entries) = fs::read_dir(scenario_dir.join(dir)) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".md"))
            .collect();
        names.sort();
        files.extend(names.into_iter().map(|name| format!("{dir}/{name}")));
    }
    files
}

pub fn print(scenario_dir: &Path, out_dir: &Path) -> Result<(), Box<dyn Error>> {
    for file in prose_files(scenario_dir) {
        let source = fs::read_to_string(scenario_dir.join(&file))?;
        let target = out_dir.join(&file);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let stripped = strip_metadata(&source);
        fs::write(&target, &stripped)?;
        println!(
            "{} → {}({} 行 → {} 行)",
            file,
            target.display(),
            source.lines().count(),
            stripped.lines().count()
        );
    }
    Ok(())
}

struct Outcome {
    stats: Vec<TableStat>,
    world: World,
    events: Vec<Event>,
    witnesses: Vec<Witness>,
    knowledge: Vec<Knowledge>,
    files: Vec<FileResult>,
    agreements: Option<(Vec<Agreement>, Vec<usize>)>,
    coverage: Vec<Coverage>,
    diagnostics: Vec<Diagnostic>,
    sources: Sources,
    graph: TravelGraph,
}

fn escape(text: &str) -> String {
    text.replace('|', "\\|")
}

fn tally(sentences: &[&SentenceResult]) -> String {
    CLASSES
        .iter()
        .map(|class| sentences.iter().filter(|s| s.class == *class).count().to_string())
        .collect::<Vec<_>>()
        .join(" | ")
}

fn render_report(outcome: &Outcome, scenario_dir: &Path) -> String {
    let mut out = String::new();
    let mut line = |text: String| {
        out.push_str(&text);
        out.push('\n');
    };
    let severity_count = |severity: Severity| {
        outcome
            .diagnostics
            .iter()
            .filter(|d| d.severity == severity)
            .count()
    };
    let parsed: usize = outcome.stats.iter().map(|s| s.parsed).sum();
    let total: usize = outcome.stats.iter().map(|s| s.total).sum();
    let footnotes: Vec<(&FileResult, &FootnoteResult)> = outcome
        .files
        .iter()
        .flat_map(|f| f.footnotes.iter().map(move |n| (f, n)))
        .collect();
    let footnotes_ok = footnotes
        .iter()
        .filter(|(_, n)| n.error.is_none() && n.sentence_line.is_some())
        .count();

    line("# 抽出プロトタイプ v2(改訂) 評価レポート".to_string());
    line(String::new());
    line(format!(
        "対象: `{}`。形態素解析は lindera {}(埋め込み IPADIC + 登場人物・場所の表から作ったユーザー辞書)。規則のみで、AI/LLM は使っていない。",
        scenario_dir.display(),
        lindera::get_version()
    ));
    line(String::new());
    line("## 1. 要約".to_string());
    line(String::new());
    line(format!("- 表の行: {parsed} / {total} 行を読めた"));
    line(format!(
        "- 見取り図(flowchart): 通れる線 {} 本、見えるだけの線 {} 本を読めた。読めなかった行 {} 行",
        outcome.world.edges.len(),
        outcome.world.sights.len(),
        outcome.world.unparsed_flowchart_lines
    ));
    if let Some((agreements, extra)) = &outcome.agreements {
        line(format!(
            "- 行動表と真値の出来事: {} / {} 件が一致。真値にない行は {} 行",
            agreements.iter().filter(|a| a.matched).count(),
            agreements.len(),
            extra.len()
        ));
    }
    line(format!(
        "- 目撃: {} 件を読めた。そこから出た「見た人が知ったこと」は {} 件",
        outcome.witnesses.len(),
        outcome.knowledge.len()
    ));
    line(format!(
        "- 脚注: {} 個。うち {} 個を読めた",
        footnotes.len(),
        footnotes_ok
    ));
    line(format!(
        "- 診断: error {} 件 / warning {} 件 / info {} 件",
        severity_count(Severity::Error),
        severity_count(Severity::Warning),
        severity_count(Severity::Info)
    ));
    line(format!(
        "- 行動表の行(持ち主が参加するもの)がハンドアウトの表にある割合: {} / {} 行",
        outcome.coverage.iter().filter(|c| c.table.is_some()).count(),
        outcome.coverage.len()
    ));
    line(String::new());

    line("## 2. 文の分類".to_string());
    line(String::new());
    line("| ファイル | 文 | read | 表と両立 | warning | out_of_scope |".to_string());
    line("|---|---|---|---|---|---|".to_string());
    for file in &outcome.files {
        let sentences: Vec<&SentenceResult> = file.sentences.iter().collect();
        line(format!(
            "| {} | {} | {} |",
            file.file,
            sentences.len(),
            tally(&sentences)
        ));
    }
    for (label, handouts_only) in [("ハンドアウトの合計", true), ("全体の合計", false)] {
        let sentences: Vec<&SentenceResult> = outcome
            .files
            .iter()
            .filter(|f| !handouts_only || f.owner.is_some())
            .flat_map(|f| f.sentences.iter())
            .collect();
        line(format!(
            "| {label} | {} | {} |",
            sentences.len(),
            tally(&sentences)
        ));
    }
    line(String::new());
    line("read は、人物・場所・時刻がそろって読めた文と、脚注で補った文。「表と両立」は、一部しか読めなかったが、読めた部分と両立する行が表にある文(警告しない。記録も作らない)。".to_string());
    line(String::new());

    line("## 3. 一部しか読めなかった文".to_string());
    line(String::new());
    line("| 場所 | 文 | 読めなかったこと | 結果 |".to_string());
    line("|---|---|---|---|".to_string());
    for file in &outcome.files {
        for sentence in file.sentences.iter().filter(|s| s.reason.is_some()) {
            let result = match (sentence.class, &sentence.covered_by) {
                (Class::Covered, Some(label)) => format!("両立: {label}"),
                (Class::Read, _) if sentence.by_footnote => "脚注で補った".to_string(),
                _ => "**warning**".to_string(),
            };
            line(format!(
                "| {}:{} | {} | {} | {} |",
                file.file,
                sentence.line,
                escape(&sentence.text),
                escape(sentence.reason.as_deref().unwrap_or("")),
                escape(&result)
            ));
        }
    }
    line(String::new());

    line("## 4. 脚注".to_string());
    line(String::new());
    line("| 脚注の場所 | 元の文 | 脚注 | 読めたか |".to_string());
    line("|---|---|---|---|".to_string());
    for (file, footnote) in &footnotes {
        let sentence = match (&footnote.sentence_line, &footnote.sentence) {
            (Some(line_number), Some(text)) => format!("{line_number}行目 {}", escape(text)),
            _ => "(参照なし)".to_string(),
        };
        line(format!(
            "| {}:{} | {} | [^{}]: {} | {} |",
            file.file,
            footnote.line,
            sentence,
            footnote.label,
            escape(&footnote.text),
            match &footnote.error {
                None if footnote.sentence_line.is_some() => "読めた".to_string(),
                None => "未使用".to_string(),
                Some(message) => format!("読めない: {}", escape(message)),
            }
        ));
    }
    line(String::new());

    line("## 5. 目撃と、見た人が知ったこと".to_string());
    line(String::new());
    line("| 行動表の行 | 目撃の文 | 見た人 | どこから | 見られた人 | 見られた場所 | 時刻 |".to_string());
    line("|---|---|---|---|---|---|---|".to_string());
    for witness in &outcome.witnesses {
        line(format!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            witness.line,
            escape(&witness.text),
            witness.viewer,
            witness.from,
            witness.seen.as_deref().unwrap_or("(人物ではない)"),
            witness.seen_place,
            format_day_span(witness.start, witness.end)
        ));
    }
    line(String::new());
    for item in &outcome.knowledge {
        line(format!(
            "- {} は「{} が {} に {} にいた」ことを知っている({TIMELINE_FILE}:{})",
            item.knower,
            item.who,
            format_day_span(item.start, item.end),
            item.place,
            item.line
        ));
    }
    line(String::new());

    line("## 6. 診断".to_string());
    line(String::new());
    if outcome.diagnostics.is_empty() {
        line("なし".to_string());
    } else {
        line("```text".to_string());
        for diagnostic in &outcome.diagnostics {
            line(check::render(diagnostic, &outcome.sources));
        }
        line("```".to_string());
    }
    line(String::new());

    line("## 7. 行動表の行と、ハンドアウトの表・地の文".to_string());
    line(String::new());
    line("| 人物 | 行動表の行 | 時刻 | 場所 | ハンドアウトの表 | 地の文・脚注の記録 |".to_string());
    line("|---|---|---|---|---|---|".to_string());
    for item in &outcome.coverage {
        line(format!(
            "| {} | {} | {} | {} | {} | {} |",
            item.owner,
            item.row.line,
            item.row.time_text(),
            item.row.place,
            match item.table {
                Some(table_line) => format!("{table_line}行目"),
                None => "**なし**".to_string(),
            },
            escape(item.prose.as_deref().unwrap_or("なし"))
        ));
    }
    line(String::new());

    line("## 8. 表の読み取り".to_string());
    line(String::new());
    line("| ファイル | 表(直前の見出し) | 読めた行 | 全行 |".to_string());
    line("|---|---|---|---|".to_string());
    for stat in &outcome.stats {
        line(format!(
            "| {} | {} | {} | {} |",
            stat.file, stat.table, stat.parsed, stat.total
        ));
    }
    line(String::new());

    line("## 9. 見取り図と移動時間".to_string());
    line(String::new());
    line("| 行 | 部屋 | 扉 | 秒 | 部屋 |".to_string());
    line("|---|---|---|---|---|".to_string());
    for edge in &outcome.world.edges {
        line(format!(
            "| {} | {} | {} | {} | {} |",
            edge.line, edge.a, edge.door, edge.seconds, edge.b
        ));
    }
    line(String::new());
    for (a, b) in &outcome.world.sights {
        line(format!("- 見えるだけの線(点線): {a} と {b}"));
    }
    line(String::new());
    line("最短の移動時間(秒)。行の場所から列の場所まで。`-` は道がない。".to_string());
    line(String::new());
    let names: Vec<&String> = outcome.world.places.iter().map(|p| &p.name).collect();
    line(format!(
        "| | {} |",
        names.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(" | ")
    ));
    line(format!("|---|{}", "---|".repeat(names.len())));
    for from in &names {
        let cells: Vec<String> = names
            .iter()
            .map(|to| match outcome.graph.shortest(from, to) {
                Some((seconds, _)) => seconds.to_string(),
                None => "-".to_string(),
            })
            .collect();
        line(format!("| {from} | {} |", cells.join(" | ")));
    }
    line(String::new());

    line("## 10. 行動表と真値の出来事".to_string());
    line(String::new());
    match &outcome.agreements {
        Some((agreements, extra)) => {
            line("一致の条件: 開始・終了・場所・いた人・死亡した人がすべて等しい行が行動表にある。".to_string());
            line(String::new());
            line("| 出来事 | 結果 |".to_string());
            line("|---|---|".to_string());
            for agreement in agreements {
                line(format!(
                    "| {} | {} |",
                    agreement.event,
                    if agreement.matched { "一致" } else { "不一致" }
                ));
            }
            line(String::new());
            if extra.is_empty() {
                line("真値のどの出来事にも対応しない行: なし".to_string());
            }
            for index in extra {
                let event = &outcome.events[*index];
                line(format!(
                    "- 真値にない行: {TIMELINE_FILE}:{} {} {} {}",
                    event.line,
                    format_day_span(event.start, event.end),
                    event.place,
                    event.who.join("・")
                ));
            }
        }
        None => line("真値のファイルを指定していないので、比較していない。".to_string()),
    }
    line(String::new());

    line("## 11. 地の文と脚注から読んだ全記録".to_string());
    line(String::new());
    line("| 場所 | 出どころ | 文 | 誰 | 場所 | 時刻 |".to_string());
    line("|---|---|---|---|---|---|".to_string());
    for file in &outcome.files {
        for presence in file
            .presences
            .iter()
            .filter(|p| p.origin != Origin::HandoutTable)
        {
            let inherited = file.sentences.iter().any(|s| {
                presence.origin == Origin::Prose
                    && s.line == presence.line
                    && s.text == presence.sentence
                    && s.reading.as_ref().is_some_and(|r| r.inherited)
            });
            line(format!(
                "| {}:{} | {} | {} | {} | {} | {}{} |",
                presence.file,
                presence.line,
                match &presence.origin {
                    Origin::Footnote(label) => format!("脚注 [^{label}]"),
                    _ => "地の文".to_string(),
                },
                escape(&presence.sentence),
                presence.who.join("・"),
                presence.place,
                presence.time_text(),
                if inherited { "(継承)" } else { "" }
            ));
        }
    }
    line(String::new());
    out.push_str(NOTES);
    out
}

const NOTES: &str = r#"## 12. 読める書き方の範囲

- 表: `|` で始まる行と、その次の `|---|` の行で始まる GFM の表。セルの中の `\|` は読む。セルの中の改行、表の入れ子は読まない。列は見出しの名前で探すので、順番は自由。
- 一覧のセル(別名、いた人など): 「、」か「,」で区切る。人物は名前でも別名でもよい。
- 別名の視点: `父(霧見誠から見て)` と書くと、その人物のハンドアウトの中でだけ使う呼び名になる。
- 時刻のセル: `1日目 19:00〜20:00`、`21:10`、`1日目 23:50〜2日目 0:10`。日付を省くと `行動表.md` の front matter の `default_day` になる。終わりの日付を省くと始まりと同じ日になる。終わりが始まりより前ならエラー。
- 地の文と脚注の時刻: `N時`、`N時M分`、`N時半`、`H:MM`、前に `N日目の` または `N日目`、後ろに `ごろ`・`すぎ`・`から`・`まで`・`〜`。日付を省くと `default_day`。
- `行動表.md`: 出来事ごとに 1 行。列は 時刻・場所・出来事・いた人・目撃。「出来事」に死亡を表す動詞があれば、その主語(主語がなく「いた人」が 1 人ならその人)が死亡したと読む。
- 目撃のセル: `見た人は、場所から、場所の人物を見た。` の形の文。見た人(登場人物 + は/が)、どこから(場所 + から)、見たもの(「場所の人物を」「場所にいる人物を」「場所の…を」「場所を」)、見る・見かける・目撃する などの動詞がそろわなければ error。時刻はその行の時刻。
- ハンドアウトの表: 列が 時刻・場所・したこと・一緒にいた人 の表。持ち主から見た行として読む。
- flowchart: ` ```mermaid ` のブロックの中の `A ---|扉の名前 N秒| B`、`A -->|…| B`、`A <-->|…| B`。向きは見ず、すべて両方向に通れる線として読む。秒数は `N秒` か `N分`。点線 `A -.-|窓| B`、`A -.->|窓| B` は、通れないが見える線として読む。`id["表示名"]` の形の点も読む。`subgraph`・`end`・`direction`・`style`・`classDef`・`class`・`linkStyle` の行と `%%` のコメントは無視する。それ以外の行はエラー。1 行に線を 2 本以上つなげる書き方と `&` は読まない。
- 脚注: `[^名前]` を文の中に置き、行頭から `[^名前]: 文。` と 1 行で定義する。定義は、参照した文と同じ節(見出しから次の見出しまで)に置く。定義の 2 行目以降は読まない。
- `print` モード: front matter、脚注の参照の印(直前の空白ごと)、脚注の定義の行を取り除く。そのあと、連続する空行を 1 行にまとめ、末尾の空行を消す。それ以外の行は 1 文字も変えない。

## 13. 分類と検査の定義

- read: 人物・場所・時計の時刻がそろった文。人物は、文の中の主語(登場人物 + は/が/も、または「あなた」)。主語がなければハンドアウトの持ち主。本文(texts)には持ち主がいないので、主語が必要。
- 時刻の継承: 同じ段落の直前の文に明示の時刻があり、当該の文に時刻がないときだけ引き継ぐ。場所と人物は引き継がない。直前の文に時刻が複数あるときは、どれも引き継がない。
- 一部しか読めなかった文:
  1. 場所は読めたが時刻がない。
  2. その文に書かれた時刻は読めたが場所がない。
  3. 時刻は直前の文から引き継いだが、主語の人物が直前の文の記録に含まれていない。
  4. 持ち主のいない本文で、場所と時刻は読めたが主語がない。
- 一部しか読めなかった文は、読めた部分(人物・場所・時刻)のすべてと両立する行が 1 つでもあれば「表と両立」とし、警告しない。記録は作らず、欠けた部分を行から補うこともしない。両立する行がなければ warning(`needs-footnote`)。照らす行は、ハンドアウトではその持ち主の表(人物は持ち主と「一緒にいた人」)と、持ち主が目撃で知ったこと。本文(texts)では `行動表.md` の全行。
- 脚注: 地の文と同じ規則で読む。主語(登場人物の名前)・場所・時計の時刻のどれかが欠けたら error。持ち主を主語に補うことも、時刻の継承もしない。
- 「ごろ」の付いた時刻は前後 5 分、「すぎ」の付いた時刻は後ろ 5 分の幅で照らす。
- 検査:
  - `contradicts-timeline`(error): 地の文・脚注の記録を、人物ごとに `行動表.md` と照らす。記録の時刻を含む行があり、どれも場所が違えば error。時刻の範囲を持つ記録は、重なる行に違う場所が 1 つでもあれば error。
  - `handout-table-mismatch`(error): ハンドアウトの表の行を、持ち主と「一緒にいた人」それぞれについて、同じ規則で `行動表.md` と照らす。
  - `not-in-timeline`(info): 記録や表の行の時刻に、その人物の行が `行動表.md` にない。
  - `handout-table-missing`(info): 持ち主が参加する `行動表.md` の行に当たる行(同じ場所・重なる時刻)が、ハンドアウトの表にない。
  - `two-places`(error): 同じ人物が、違う場所の 2 つの出来事に、重なる時間にいる。端の 1 点だけが重なる場合は数えない。
  - `travel-time`(error): 同じ人物の続く 2 つの出来事の間の空き時間が、flowchart の最短の移動時間より短い。時刻は分の単位なので、59 秒までの不足は見逃す。`no-route`(error): 道がない。
  - `dead-person`(error): 死亡した時刻より後に始まる出来事の「いた人」に、その人物がいる。
  - `witness-not-there`(error): 見た人が、その行の時刻に「どこから」の場所にいる行がない。
  - `witness-nothing-to-see`(error): 見られた人物が、その行の時刻に、見られた場所にいる行がない。
  - `witness-no-sight`(error): 見た場所と見られた場所が、同じでも、flowchart の線 1 本(実線か点線)でつながってもいない。
  - `witness-unreadable`(error): 目撃の文を読めない。
  - `forgery-undetectable`(error): 「偽造した人」のあるカードに、「見破るカード」がないか、その名前のカードがない。
  - `footnote-unreadable`・`footnote-undefined`(error)、`footnote-unused`・`footnote-outside-section`(warning)。
  - `html-in-prose`(warning): ハンドアウトか本文に HTML のタグがある。`table-too-wide`(warning): ハンドアウトか本文の表の 1 行が、セルの文字数と区切りを合わせて半角 76 字ぶんを超える(全角は 2 字と数える)。A4 縦・10.5 ポイントで 1 行に収まる目安で、厳密な値ではない。
  - `companion-mismatch` は、行動表を 1 つの表にしたので廃止した。

## 14. 前の版から変えた規則

- 「場所はあるが時刻がない」の warning から、文末が過去形という条件を外した。表との両立の検査で置き換えた。表のないハンドアウトでは、場所だけ読めた文はすべて warning になる。
- 「登場人物が主語で、移動・滞在の動詞があるが、場所も時刻もない」文は、warning の対象から外して out_of_scope にした。場所も時刻もないと、表と照らせるのは「その人物が表のどこかに出てくるか」だけで、検査として意味がないため。
- 一部しか読めない文は、表と両立すれば警告しない(上の定義)。
- v1 の評価(12 / 20)には影響しない。v1 の `out/report.md` と `out/extracted.json` は、変更の前後で同一。
"#;

pub struct Options<'a> {
    pub scenario_dir: &'a Path,
    pub truth_file: Option<&'a Path>,
    pub out_file: &'a Path,
    pub judge: Option<&'a Judge>,
    pub write_marks: bool,
    pub brief: bool,
    pub certificate: Option<&'a Path>,
    pub judge_dump: Option<&'a Path>,
}

pub fn run(options: &Options) -> Result<bool, Box<dyn Error>> {
    let mut loader = Loader::new(options.scenario_dir);
    let world = loader.load_world()?;
    let entities: Entities = world.entities();
    let analyzer = Analyzer::new(&entities)?;
    let declared_day = loader.load_default_day()?;
    let default_day = declared_day.unwrap_or(1);
    let extractor = Extractor {
        analyzer: &analyzer,
        entities: &entities,
        default_day,
    };
    let (events, witnesses) = loader.load_timeline(&extractor, declared_day)?;
    let game = loader.load_game(&entities)?;
    let secrets = &game.secrets;
    let rows = scenario::person_rows(&events);
    let (witness_diagnostics, knowledge) = check::check_witnesses(&witnesses, &rows, &world);

    let mut files = Vec::new();
    let mut prose_diagnostics = Vec::new();
    for file in prose_files(options.scenario_dir) {
        let path = options.scenario_dir.join(&file);
        let doc = md::load(&path)?;
        let metadata = |key: &str| {
            doc.front_matter
                .iter()
                .find(|(_, found_key, _)| found_key == key)
                .map(|(_, _, value)| value.clone())
        };
        let before_vote = metadata("at").is_some_and(|at| at != "end");
        let audience = match file.starts_with("texts/") && before_vote {
            true => metadata("audience"),
            false => None,
        };
        loader.sources.insert(&file, doc.lines.clone());
        lint_layout(&file, &doc.lines, &mut prose_diagnostics);
        let handout = prose::load_handout(&path)?;
        let owner = if handout.character.is_empty() {
            None
        } else {
            match entities.person_id(&handout.character) {
                Some(owner) => Some(owner.to_string()),
                None => {
                    prose_diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "unknown-person",
                        file: file.clone(),
                        line: 2,
                        message: format!(
                            "character「{}」が登場人物の名前にない",
                            handout.character
                        ),
                        notes: Vec::new(),
                        ..Default::default()
                    });
                    None
                }
            }
        };
        let tables = loader.handout_tables(&file, &doc, &entities, declared_day);
        let mut known: Vec<Known> = Vec::new();
        let mut table_presences = Vec::new();
        match &owner {
            Some(owner) => {
                for row in tables.iter().flat_map(|t| t.rows.iter()) {
                    let mut who = vec![owner.clone()];
                    who.extend(row.companions.iter().cloned());
                    known.push(Known {
                        who: who.clone(),
                        place: row.place.clone(),
                        start: row.start,
                        end: row.end,
                        label: format!(
                            "表の {}行目({} {})",
                            row.line,
                            format_day_span(row.start, row.end),
                            row.place
                        ),
                    });
                    table_presences.push(Presence {
                        file: file.clone(),
                        line: row.line,
                        sentence: row.action.clone(),
                        who,
                        place: row.place.clone(),
                        start: row.start,
                        end: row.end,
                        approx: Approx::Exact,
                        origin: Origin::HandoutTable,
                    });
                }
                for item in knowledge.iter().filter(|k| k.knower == *owner) {
                    known.push(Known {
                        who: vec![item.who.clone()],
                        place: item.place.clone(),
                        start: item.start,
                        end: item.end,
                        label: format!("{TIMELINE_FILE}:{} の目撃「{}」", item.line, item.text),
                    });
                }
            }
            None => {
                for event in &events {
                    known.push(Known {
                        who: event.who.clone(),
                        place: event.place.clone(),
                        start: event.start,
                        end: event.end,
                        label: format!(
                            "{TIMELINE_FILE}:{}({} {})",
                            event.line,
                            format_day_span(event.start, event.end),
                            event.place
                        ),
                    });
                }
            }
        }
        let mut result = process_file(
            &file,
            &handout,
            owner.as_deref(),
            &known,
            &extractor,
            secrets,
            &entities,
            &mut prose_diagnostics,
        )?;
        result.presences.extend(table_presences);
        result.tables = tables;
        result.audience = audience;
        files.push(result);
    }
    let invalid_secrets: Vec<String> = loader
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "unknown-card" && diagnostic.file == scenario::SECRETS_FILE)
        .filter_map(|diagnostic| {
            loader
                .sources
                .lines(scenario::SECRETS_FILE)
                .and_then(|lines| lines.get(diagnostic.line - 1))
                .and_then(|line| md::split_cells(line).first().cloned())
        })
        .collect();
    prose_diagnostics.retain(|diagnostic| {
        diagnostic.code != "mark-unreadable"
            || !invalid_secrets
                .iter()
                .any(|secret| diagnostic.message.contains(&format!("「{secret}」")))
    });
    let Loader {
        mut diagnostics,
        sources,
        stats,
        ..
    } = loader;
    diagnostics.extend(prose_diagnostics);
    diagnostics.extend(witness_diagnostics);
    let endings = endings::check(options.scenario_dir, &game.action_names)?;
    diagnostics.extend(endings.diagnostics);
    let person_names: Vec<&str> = world.persons.iter().map(|person| person.name.as_str()).collect();
    let card_lines: Vec<(&str, usize)> = game.cards.iter().map(|card| (card.name.as_str(), card.line)).collect();
    diagnostics.extend(crate::assets::check(options.scenario_dir, &person_names, &card_lines)?);

    let graph = TravelGraph::new(&world);
    let presences: Vec<Presence> = files.iter().flat_map(|f| f.presences.clone()).collect();
    diagnostics.extend(check::check_presences(&presences, &rows));
    diagnostics.extend(check::check_two_places(&rows));
    diagnostics.extend(check::check_travel(&rows, &graph));
    diagnostics.extend(check::check_dead(&rows));
    let timing = timeline::solve(&timeline::stays_of(&rows, &presences), &graph);
    let physical = ["two-places", "travel-time", "no-route", "contradicts-timeline", "handout-table-mismatch"];
    let explained = diagnostics.iter().any(|d| physical.contains(&d.code));
    let timing_line = match (explained, timing.diagnostics.is_empty()) {
        (false, true) => Some(format!(
            "居場所の記述 {} 件から作った時刻の制約 {} 本を、同時に満たす時刻の割り当てがある",
            timing.stays, timing.constraints
        )),
        _ => None,
    };
    if !explained {
        diagnostics.extend(timing.diagnostics);
    }
    let (knowledge_section, written) = {
        let players: Vec<&str> = files.iter().filter_map(|file| file.owner.as_deref()).collect();
        let documents: Vec<knows::Document> = files
            .iter()
            .filter_map(|file| {
                let reader = file.owner.as_deref().unwrap_or("");
                let readers = match (file.owner.as_deref(), file.audience.as_deref()) {
                    (Some(owner), _) => vec![owner],
                    (None, Some("all")) => players.clone(),
                    (None, Some(names)) => players
                        .iter()
                        .copied()
                        .filter(|player| names.split('、').any(|name| name.trim() == *player))
                        .collect(),
                    (None, None) => return None,
                };
                Some(knows::Document {
                    file: &file.file,
                    reader,
                    readers,
                    sentences: file
                        .sentences
                        .iter()
                        .map(|sentence| (sentence.line, sentence.text.as_str()))
                        .collect(),
                    marks: &file.marks,
                })
            })
            .collect();
        if let Some(path) = options.judge_dump {
            knows::dump(&documents, &world.persons, secrets, path)?;
        }
        let state = knows::read(
            &documents,
            &world.persons,
            secrets,
            options.judge,
            &mut diagnostics,
        )?;
        diagnostics.extend(knows::check(&state, &documents, secrets));
        let written = match options.write_marks {
            true => Some(knows::write_marks(options.scenario_dir, &state, secrets)?),
            false => None,
        };
        (knows::render(&state, &documents, secrets), written)
    };
    let coverage = coverage(&files, &rows);
    for file in files.iter().filter(|f| !f.tables.is_empty()) {
        for item in coverage
            .iter()
            .filter(|c| Some(&c.owner) == file.owner.as_ref() && c.table.is_none())
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Info,
                code: "handout-table-missing",
                file: file.file.clone(),
                line: file.tables[0].header_line,
                message: format!(
                    "{} が参加する出来事({} {})が、ハンドアウトの表にない",
                    item.owner,
                    item.row.time_text(),
                    item.row.place
                ),
                notes: vec![check::row_ref(&item.row)],
                ..Default::default()
            });
        }
    }
    let model = play::build(&game, &world.persons, &mut diagnostics);
    let proof = model.as_ref().map(|model| play::check(&game, model));
    let mut proved: Vec<String> = timing_line.into_iter().collect();
    let mut play_section = String::new();
    if let (Some(model), Some(proof)) = (&model, proof) {
        play_section = play::render(&proof, model);
        diagnostics.extend(proof.diagnostics);
        proved.extend(proof.proved);
        proved.extend(endings.proved);
        if let Some(certificate) = &proof.certificate {
            if let Some(path) = options.certificate {
                fs::write(path, serde_json::to_string_pretty(certificate)?)?;
            }
            match verify::verify(certificate) {
                Ok(lines) => proved.push(format!(
                    "上の結果の証明書 {} 件を、探索とは別の検査器で確かめた",
                    lines.len()
                )),
                Err(message) => diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "proof-rejected",
                    file: scenario::DEDUCTIONS_FILE.to_string(),
                    line: 1,
                    message: format!("証明書が検査器に通らなかった。ツールの不具合である: {message}"),
                    ..Default::default()
                }),
            }
        }
    }
    diagnostics.sort_by_key(|d| d.severity);

    let agreements = match options.truth_file {
        Some(path) => {
            let truth_events = truth::load_events(path)?;
            Some(compare_with_truth(
                &truth_events,
                &events,
                (default_day - 1) * MINUTES_PER_DAY,
            ))
        }
        None => None,
    };
    let has_errors = diagnostics.iter().any(|d| d.severity == Severity::Error);
    let outcome = Outcome {
        stats,
        world,
        events,
        witnesses,
        knowledge,
        files,
        agreements,
        coverage,
        diagnostics,
        sources,
        graph,
    };
    let mut report = render_report(&outcome, options.scenario_dir);
    report.push_str(&knowledge_section);
    report.push_str(&play_section);
    if let Some(parent) = options.out_file.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(options.out_file, &report)?;
    match options.brief {
        true => {
            let color = std::io::stdout().is_terminal();
            for diagnostic in &outcome.diagnostics {
                println!("{}", check::render_with(diagnostic, &outcome.sources, color));
            }
            for line in &proved {
                println!("証明済み: {line}");
            }
            println!("{}", check::summary(&outcome.diagnostics, color));
        }
        false => println!("{report}"),
    }
    if let Some(written) = written {
        println!("{written}");
    }
    Ok(has_errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{PersonSpec, PlaceSpec};
    use crate::rules::{Motion, TimeValue};
    use crate::scenario::parse_time_cell;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn entities() -> Entities {
        let person = |name: &str, alias: &str| PersonSpec {
            name: name.to_string(),
            aliases: vec![(alias.to_string(), None)],
            room: "冴の部屋".to_string(),
        };
        let place = |name: &str| PlaceSpec {
            name: name.to_string(),
            aliases: Vec::new(),
        };
        Entities::from_tables(
            &[person("白石冴", "冴"), person("早瀬透", "透"), person("日向朔", "日向")],
            &[
                place("厨房"),
                place("冴の部屋"),
                place("1階の廊下"),
                place("舞台"),
                place("下手袖"),
            ],
            &["厨房の扉".to_string()],
        )
    }

    fn with_extractor<T>(default_day: u32, run: impl Fn(&Extractor) -> T) -> T {
        let entities = entities();
        let analyzer = Analyzer::new(&entities).unwrap();
        run(&Extractor {
            analyzer: &analyzer,
            entities: &entities,
            default_day,
        })
    }

    #[test]
    fn a_sentence_with_two_clocks_is_not_inherited() {
        with_extractor(1, |extractor| {
            let two = extractor
                .analyze("21 時 15 分に冴の部屋を出て、21 時 17 分に厨房に入った。", "白石冴")
                .unwrap();
            assert!(two.several_clocks);
            let one = extractor.analyze("21 時 15 分に冴の部屋を出た。", "白石冴").unwrap();
            assert!(!one.several_clocks);
            let next = extractor.analyze("透は厨房にいた。", "白石冴").unwrap();
            let previous = |several| Inheritable {
                paragraph: 1,
                time: two.time.clone().unwrap(),
                several,
                placed: Vec::new(),
            };
            assert!(matches!(classify(&next, Some("白石冴"), Some(&previous(false))), Verdict::Read(_)));
            match classify(&next, Some("白石冴"), Some(&previous(true))) {
                Verdict::Partial(partial) => assert!(partial.reason.contains("時刻が複数")),
                _ => panic!("the time was inherited"),
            }
        });
    }

    fn handout_of(name: &str, text: &str) -> Handout {
        let path = std::env::temp_dir().join(format!("mdm-handout-{name}.md"));
        fs::write(&path, text).unwrap();
        prose::load_handout(&path).unwrap()
    }

    fn processed(handout: &Handout, secrets: &[Secret]) -> (FileResult, Vec<Diagnostic>) {
        with_extractor(1, |extractor| {
            let mut diagnostics = Vec::new();
            let result = process_file(
                "texts/試し.md",
                handout,
                None,
                &[],
                extractor,
                secrets,
                extractor.entities,
                &mut diagnostics,
            )
            .unwrap();
            (result, diagnostics)
        })
    }

    #[test]
    fn a_footnote_places_the_person_for_the_next_sentence() {
        let handout = handout_of(
            "placed-by-footnote",
            "21 時 10 分、冴は透を見かけた[^透]。冴は包丁を握った。\n\n[^透]: 白石冴は、1日目の21時10分、厨房にいた。\n",
        );
        let (_, diagnostics) = processed(&handout, &[]);
        let codes: Vec<&str> = diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert!(!codes.contains(&"needs-footnote"), "{codes:?}");
    }

    #[test]
    fn a_footnote_places_only_the_people_it_names() {
        let handout = handout_of(
            "placed-only-named",
            "21 時 10 分、冴は透を見かけた[^透]。透は包丁を握った。\n\n[^透]: 白石冴は、1日目の21時10分、厨房にいた。\n",
        );
        let (_, diagnostics) = processed(&handout, &[]);
        let warned: Vec<&str> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "needs-footnote")
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].contains("早瀬透 がどこにいたかが分からない"), "{warned:?}");
    }

    #[test]
    fn a_denial_of_a_paragraph_covers_every_sentence_in_it() {
        let handout = handout_of(
            "denied-paragraph",
            "雨が降っていた。窓が鳴った。[^天気]遺書は偽物だった。\n\n次の段落は別だ。\n\n[^天気]: 確認: この段落は、天気と物音だけを述べており、「誠と透は異母兄弟である」には触れていない。\n",
        );
        let secrets = vec![Secret {
            line: 3,
            text: "誠と透は異母兄弟である".to_string(),
            knowers: Vec::new(),
            cards: Vec::new(),
        }];
        let (result, diagnostics) = processed(&handout, &secrets);
        assert!(diagnostics.is_empty(), "{:?}", diagnostics.iter().map(|d| &d.message).collect::<Vec<_>>());
        let covered: Vec<&str> = result.marks.iter().map(|marked| marked.sentence.as_str()).collect();
        assert_eq!(covered, vec!["雨が降っていた。", "窓が鳴った。", "遺書は偽物だった。"]);
    }

    #[test]
    fn a_denial_of_a_sentence_covers_only_that_sentence() {
        let handout = handout_of(
            "denied-sentence",
            "雨が降っていた。窓が鳴った。[^天気]遺書は偽物だった。\n\n[^天気]: 確認: この文は、天気だけを述べており、「誠と透は異母兄弟である」には触れていない。\n",
        );
        let secrets = vec![Secret {
            line: 3,
            text: "誠と透は異母兄弟である".to_string(),
            knowers: Vec::new(),
            cards: Vec::new(),
        }];
        let (result, _) = processed(&handout, &secrets);
        let covered: Vec<&str> = result.marks.iter().map(|marked| marked.sentence.as_str()).collect();
        assert_eq!(covered, vec!["窓が鳴った。"]);
    }

    fn read(text: &str, default_day: u32) -> Result<(u32, u32), String> {
        with_extractor(default_day, |extractor| {
            footnote_reading(&extractor.analyze(text, "").unwrap()).map(|r| (r.start, r.end))
        })
    }

    #[test]
    fn table_time_survives_midnight() {
        assert_eq!(parse_time_cell("1日目 23:50〜2日目 0:10", None), Ok((1430, 1450)));
        assert_eq!(parse_time_cell("2日目 0:10", Some(1)), Ok((1450, 1450)));
        assert_eq!(parse_time_cell("19:00〜20:00", Some(1)), Ok((1140, 1200)));
        assert_eq!(parse_time_cell("2日目 23:00〜23:30", Some(1)), Ok((2820, 2850)));
        assert!(parse_time_cell("23:50〜0:10", Some(1)).is_err());
        assert!(parse_time_cell("19:00", None).is_err());
        assert!(parse_time_cell("25:00", Some(1)).is_err());
    }

    #[test]
    fn prose_time_survives_midnight() {
        assert_eq!(
            read("白石冴は、1日目の23時50分から2日目の0時10分まで、厨房にいた。", 1),
            Ok((1430, 1450))
        );
        assert_eq!(read("白石冴は、2日目の0時10分ごろ、厨房にいた。", 1), Ok((1450, 1450)));
        assert_eq!(read("白石冴は、2日目 0:10 に厨房にいた。", 1), Ok((1450, 1450)));
        assert_eq!(read("白石冴は、0時10分、厨房にいた。", 2), Ok((1450, 1450)));
        assert_eq!(read("白石冴は、21時10分、厨房にいた。", 1), Ok((1270, 1270)));
        assert!(read("白石冴は、23時50分から0時10分まで、厨房にいた。", 1).is_err());
    }

    #[test]
    fn footnote_needs_subject_place_and_time() {
        assert!(read("1日目の21時10分ごろ、厨房にいた。", 1).is_err());
        assert!(read("白石冴は、厨房にいた。", 1).is_err());
        assert!(read("白石冴は、1日目の21時10分ごろ、台所にいた。", 1).is_err());
        assert!(read("白石冴は、1日目の21時10分ごろ、厨房の扉を開けた。", 1).is_err());
    }

    #[test]
    fn a_clock_followed_by_no_keeps_its_minutes() {
        with_extractor(1, |extractor| {
            let analysis = extractor
                .analyze("二幕の途中、日向は 20 時 28 分の暗転で下手袖へはけた。", "日向朔")
                .unwrap();
            assert_eq!(analysis.time.unwrap().value, Some(TimeValue::Point(1228)));
        });
    }

    #[test]
    fn a_sentence_saying_someone_was_away_does_not_place_them_there() {
        with_extractor(1, |extractor| {
            let placed: Vec<&str> = [
                "20 時 30 分から 20 時 37 分まで、日向は早替えのため舞台を離れていた。",
                "20 時 30 分から 20 時 37 分まで、日向は舞台を出ていた。",
                "20 時 30 分から 20 時 37 分まで、日向は舞台から離れていた。",
                "20 時 30 分には、日向は舞台を離れていた。",
                "20 時 30 分から 20 時 37 分まで、日向は舞台にいなかった。",
                "20 時 30 分から 20 時 37 分まで、日向は舞台を空けていた。",
                "20 時 30 分から 20 時 37 分まで、日向は舞台に不在だった。",
            ]
            .into_iter()
            .filter(|text| {
                let analysis = extractor.analyze(text, "日向朔").unwrap();
                matches!(classify(&analysis, Some("日向朔"), None), Verdict::Read(_))
            })
            .collect();
            assert_eq!(placed, Vec::<&str>::new());
        });
    }

    #[test]
    fn leaving_a_place_at_a_moment_still_places_the_person_there() {
        with_extractor(1, |extractor| {
            let analysis = extractor.analyze("20 時 37 分に、日向は舞台を離れた。", "日向朔").unwrap();
            let chosen = analysis.chosen.unwrap();
            assert_eq!((chosen.place.as_str(), chosen.motion), ("舞台", Motion::Leave));
            let analysis = extractor.analyze("20 時 37 分に、日向は舞台を出ていった。", "日向朔").unwrap();
            assert_eq!(analysis.chosen.unwrap().place, "舞台");
        });
    }

    #[test]
    fn sighting_needs_viewer_origin_and_target() {
        let sighting = |text: &str| {
            with_extractor(1, |extractor| {
                extractor
                    .analyze_sighting(text)
                    .map(|s| (s.viewer, s.from, s.seen, s.seen_place))
                    .map_err(|e| e.to_string())
            })
        };
        let full = |seen: Option<&str>| {
            Ok((
                "早瀬透".to_string(),
                "1階の廊下".to_string(),
                seen.map(|s| s.to_string()),
                "厨房".to_string(),
            ))
        };
        assert_eq!(sighting("早瀬透は、1階の廊下から、厨房の白石冴を見た。"), full(Some("白石冴")));
        assert_eq!(sighting("透が 1 階の廊下から厨房にいる冴を見かけた。"), full(Some("白石冴")));
        assert_eq!(sighting("早瀬透は、1階の廊下から、厨房の明かりを見た。"), full(None));
        assert!(sighting("1階の廊下から、厨房の白石冴を見た。").is_err());
        assert!(sighting("早瀬透は、厨房の白石冴を見た。").is_err());
        assert!(sighting("早瀬透は、1階の廊下から、白石冴を見た。").is_err());
        assert!(sighting("早瀬透は、1階の廊下から、厨房の白石冴を見なかった。").is_err());
    }

    #[test]
    fn flowchart_subset() {
        let doc = md::parse(
            "```mermaid\nflowchart LR\n  %% note\n  a[\"書斎\"] -->|書斎の扉 2分| b[\"1階の廊下\"]\n  b ---|配膳口 3秒| 厨房\n  厨房 --- 食堂\n  冴の部屋 -.-|窓| 物置\n  A -- x --- B --- C\n```\n",
        );
        let graph = md::parse_flowchart(&doc.mermaid[0]);
        let edges: Vec<(&str, &str, Option<&str>, bool)> = graph
            .edges
            .iter()
            .map(|e| (e.left.as_str(), e.right.as_str(), e.label.as_deref(), e.dotted))
            .collect();
        assert_eq!(
            edges,
            vec![
                ("書斎", "1階の廊下", Some("書斎の扉 2分"), false),
                ("1階の廊下", "厨房", Some("配膳口 3秒"), false),
                ("厨房", "食堂", None, false),
                ("冴の部屋", "物置", Some("窓"), true),
            ]
        );
        assert_eq!(graph.unparsed.len(), 1);
    }

    #[test]
    fn print_removes_footnotes_cleanly() {
        let source = "---\ncharacter: 白石冴\n---\n# 題\n\n## 夜\n\n宗一郎が机に伏していた[^遺体]。肩に触れた。\n\n次の段落 [^b]\n\n[^遺体]: 霧見宗一郎は、書斎にいた。\n[^b]: 白石冴は、厨房にいた。\n\n## 目的\n\n- 当てる。\n\n\n";
        assert_eq!(
            strip_metadata(source),
            "# 題\n\n## 夜\n\n宗一郎が机に伏していた。肩に触れた。\n\n次の段落\n\n## 目的\n\n- 当てる。\n"
        );
        assert_eq!(strip_metadata("行末の空白  \n次\n"), "行末の空白  \n次\n");
    }

    fn copy_dir(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            if path.is_dir() {
                copy_dir(&path, &target);
            } else {
                fs::copy(path, target).unwrap();
            }
        }
    }

    fn introduction_case(name: &str, secret: &str) -> String {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/霧見館の遺言-v2");
        let dir: PathBuf = std::env::temp_dir().join(format!("mdm-introduction-{name}"));
        let _ = fs::remove_dir_all(&dir);
        copy_dir(&source, &dir);
        let introduction = dir.join("texts/導入.md");
        let mut text = fs::read_to_string(&introduction).unwrap();
        text.push_str(&format!(
            "\n全員に秘密が伝わった。[^共有]\n\n[^共有]: この文は、「{secret}」を伝えている。\n"
        ));
        fs::write(introduction, text).unwrap();
        let report = dir.join("report.md");
        run(&Options {
            scenario_dir: &dir,
            truth_file: None,
            out_file: &report,
            judge: None,
            write_marks: false,
            brief: true,
            certificate: None,
            judge_dump: None,
        })
        .unwrap();
        fs::read_to_string(report).unwrap()
    }

    #[test]
    fn introduction_secret_groups_undeclared_players() {
        let report = introduction_case("partial", "冴は 21 時すぎに厨房でワインの瓶を開けていた");
        assert_eq!(report.matches("error[knows-undeclared]").count(), 1);
        assert!(report.contains("霧見誠 は秘密"));
    }

    #[test]
    fn judge_dump_lists_documents_sentences_and_secrets() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/霧見館の遺言-v2");
        let dump = std::env::temp_dir().join("mdm-judge-dump.json");
        let report = std::env::temp_dir().join("mdm-judge-dump-report.md");
        run(&Options {
            scenario_dir: &source,
            truth_file: None,
            out_file: &report,
            judge: None,
            write_marks: false,
            brief: true,
            certificate: None,
            judge_dump: Some(&dump),
        })
        .unwrap();
        let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(&dump).unwrap()).unwrap();
        let documents = value["documents"].as_array().unwrap();
        let handout = documents.iter().find(|document| document["file"] == "handouts/早瀬透.md").unwrap();
        assert_eq!(handout["reader"], "早瀬透");
        assert!(handout["cast"].as_str().unwrap().contains("- 早瀬透"));
        assert!(!handout["sentences"].as_array().unwrap().is_empty());
        let secrets = value["secrets"].as_array().unwrap();
        assert!(secrets.iter().any(|secret| secret["text"] == "透は宗一郎に 300 万円の借金がある" && secret["knowers"][0] == "早瀬透"));
        assert!(documents.iter().flat_map(|document| document["marks"].as_array().unwrap()).any(|mark| mark["kind"] == "tells"));
    }

    #[test]
    fn a_text_handed_out_later_is_read_by_its_audience() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/霧見館の遺言-v2");
        let dir: PathBuf = std::env::temp_dir().join("mdm-later-text");
        let _ = fs::remove_dir_all(&dir);
        copy_dir(&source, &dir);
        fs::write(
            dir.join("texts/知らせ.md"),
            "---\naudience: 霧見誠、早瀬透\nat: 2 回目の調査の前\n---\n# 知らせ\n\n二人に秘密が伝わった。[^知らせ]\n\n[^知らせ]: この文は、「冴は 21 時すぎに厨房でワインの瓶を開けていた」を伝えている。\n",
        )
        .unwrap();
        let report = dir.join("report.md");
        run(&Options {
            scenario_dir: &dir,
            truth_file: None,
            out_file: &report,
            judge: None,
            write_marks: false,
            brief: true,
            certificate: None,
            judge_dump: None,
        })
        .unwrap();
        let report = fs::read_to_string(report).unwrap();
        assert_eq!(report.matches("error[knows-undeclared]").count(), 1);
        assert!(report.contains("霧見誠 は秘密"));
        assert!(!report.contains("早瀬透 は秘密"));
    }

    #[test]
    fn introduction_secret_known_by_everyone_adds_no_diagnostic() {
        let report = introduction_case("all", "宗一郎は農薬の中毒で死んだ");
        assert!(!report.contains("error[knows-undeclared]"));
    }
}
