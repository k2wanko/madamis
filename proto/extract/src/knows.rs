use crate::check::{Diagnostic, Severity};
use crate::entities::Entities;
use crate::judge::{Judge, Level, Pair, Verdict};
use crate::scenario::{Person, SECRETS_FILE, Secret};
use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

const CONFIRM_PREFIXES: [&str; 2] = ["確認:", "確認："];
const TELLS_WORD: &str = "を伝えている";
const REFERS_WORD: &str = "を指す";
const REFERS_STEM: &str = "を指";
const DENIES_WORD: &str = "触れていない";
const PARAGRAPH_WORD: &str = "この段落";
const JOINERS: [char; 8] = ['、', 'と', 'や', '・', 'に', 'も', ' ', '　'];
const WRITTEN_LABEL: &str = "秘";
pub const TELLS_EXAMPLE: &str = "この文は、「誠と透は異母兄弟である」を伝えている。";
pub const DENIES_EXAMPLE: &str =
    "確認: この文の「兄」は、早瀬健を指す。「誠と透は異母兄弟である」には触れていない。";
pub const DENIES_MANY_EXAMPLE: &str =
    "確認: この文は、天気だけを述べており、「誠と透は異母兄弟である」「遺書は偽物である」には触れていない。";

#[derive(Clone)]
pub enum Mark {
    Tells {
        secret: usize,
    },
    Denies {
        secret: usize,
        phrase: String,
        referent: String,
        paragraph: bool,
    },
}

impl Mark {
    fn secret(&self) -> usize {
        match self {
            Mark::Tells { secret } | Mark::Denies { secret, .. } => *secret,
        }
    }

    pub fn covers_paragraph(&self) -> bool {
        matches!(self, Mark::Denies { paragraph: true, .. })
    }
}

pub struct Marked {
    pub line: usize,
    pub footnote_line: usize,
    pub label: String,
    pub sentence: String,
    pub mark: Mark,
}

pub struct Document<'a> {
    pub file: &'a str,
    pub reader: &'a str,
    pub readers: Vec<&'a str>,
    pub sentences: Vec<(usize, &'a str)>,
    pub marks: &'a [Marked],
}

pub enum Source {
    Mark { label: String, footnote_line: usize },
    Ai { probability: f64 },
}

pub struct Told {
    pub file: String,
    pub line: usize,
    pub sentence: String,
    pub readers: Vec<String>,
    pub secret: usize,
    pub source: Source,
}

pub struct State {
    pub told: Vec<Told>,
    pub unsure: Vec<Told>,
    pub labelled_by: Option<String>,
}

fn quotes(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('「') {
        let after = &rest[open + '「'.len_utf8()..];
        let Some(close) = after.find('」') else { break };
        found.push(&after[..close]);
        rest = &after[close + '」'.len_utf8()..];
    }
    found
}

fn secret_index(quoted: &str, secrets: &[Secret]) -> Result<usize, String> {
    let wanted = quoted.trim_end_matches('。');
    let matches: Vec<usize> = secrets
        .iter()
        .enumerate()
        .filter(|(_, secret)| !wanted.is_empty() && secret.text.contains(wanted))
        .map(|(index, _)| index)
        .collect();
    match matches.as_slice() {
        [index] => Ok(*index),
        [] => Err(format!("「{quoted}」に当たる秘密が {SECRETS_FILE} にない")),
        _ => Err(format!("「{quoted}」に当たる秘密が {SECRETS_FILE} に複数ある")),
    }
}

fn denied(head: &str) -> (&str, Vec<&str>) {
    let mut found = Vec::new();
    let Some(close) = head.rfind('」') else {
        return (head, found);
    };
    let mut rest = &head[..close + '」'.len_utf8()];
    while let Some(inner) = rest.strip_suffix('」') {
        let Some(open) = inner.rfind('「') else { break };
        found.push(&inner[open + '「'.len_utf8()..]);
        rest = inner[..open].trim_end_matches(JOINERS);
    }
    found.reverse();
    (rest, found)
}

fn parse_denial(
    body: &str,
    sentence: &str,
    secrets: &[Secret],
    entities: &Entities,
) -> Result<Vec<Mark>, String> {
    let Some(at) = body.find(DENIES_WORD) else {
        return Err(format!("結論を「…には{DENIES_WORD}」と書く"));
    };
    let (reason, quoted) = denied(&body[..at]);
    if quoted.is_empty() {
        return Err(format!("{DENIES_WORD}秘密を、「…には{DENIES_WORD}」の直前に「」で引用する"));
    }
    let mut phrase = "";
    let mut referent = "";
    if let (Some(first), Some(_)) = (quotes(reason).first(), reason.find(REFERS_STEM)) {
        phrase = first;
        if !sentence.contains(phrase) {
            return Err(format!("引用した語句「{phrase}」が、今の文にない"));
        }
        let after_phrase = reason.find('」').map_or(0, |at| at + '」'.len_utf8());
        let named = reason[after_phrase..]
            .find(REFERS_STEM)
            .map(|at| reason[after_phrase..after_phrase + at].trim())
            .ok_or_else(|| format!("「{phrase}」が何{REFERS_WORD}かが書かれていない"))?;
        let named = named
            .strip_prefix('は')
            .unwrap_or(named)
            .trim_start_matches(['、', ' ', '　']);
        referent = entities.person_id(named).unwrap_or(named);
    }
    let paragraph = phrase.is_empty() && reason.trim_start().starts_with(PARAGRAPH_WORD);
    quoted
        .iter()
        .map(|quoted| {
            secret_index(quoted, secrets).map(|secret| Mark::Denies {
                secret,
                phrase: phrase.to_string(),
                referent: referent.to_string(),
                paragraph,
            })
        })
        .collect()
}

pub fn parse_mark(
    text: &str,
    sentence: &str,
    secrets: &[Secret],
    entities: &Entities,
) -> Option<Result<Vec<Mark>, String>> {
    let text = text.trim();
    if let Some(body) = CONFIRM_PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
    {
        return Some(parse_denial(body, sentence, secrets, entities));
    }
    if !text.contains(TELLS_WORD) {
        return None;
    }
    let quoted = quotes(text);
    if quoted.is_empty() {
        return Some(Err("伝えている秘密を「」で引用する".to_string()));
    }
    Some(
        quoted
            .iter()
            .map(|quoted| secret_index(quoted, secrets).map(|secret| Mark::Tells { secret }))
            .collect(),
    )
}

fn cast_for(persons: &[Person], reader: &str) -> String {
    persons
        .iter()
        .map(|person| {
            let mut parts = Vec::new();
            let description = if person.intro.is_empty() {
                &person.role
            } else {
                &person.intro
            };
            if !description.is_empty() {
                parts.push(description.clone());
            }
            let aliases: Vec<&str> = person
                .aliases
                .iter()
                .filter(|(_, viewpoint)| viewpoint.as_deref().is_none_or(|v| v == reader))
                .map(|(alias, _)| alias.as_str())
                .collect();
            if !aliases.is_empty() {
                parts.push(format!("別名: {}", aliases.join("、")));
            }
            if parts.is_empty() {
                format!("- {}", person.name)
            } else {
                format!("- {}: {}", person.name, parts.join("。"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn audience_level(verdict: &Verdict, readers: &[&str], secret: &Secret) -> (Level, f64) {
    let undeclared = readers
        .iter()
        .any(|reader| !secret.knowers.iter().any(|knower| knower == reader));
    if undeclared {
        (verdict.strict_level, verdict.strict_probability)
    } else {
        (verdict.level, verdict.probability)
    }
}

fn tells_text(secret: &Secret) -> String {
    format!("この文は、「{}」{TELLS_WORD}。", secret.text)
}

fn mark_json(marked: &Marked) -> serde_json::Value {
    match &marked.mark {
        Mark::Tells { secret } => serde_json::json!({
            "kind": "tells",
            "label": marked.label,
            "line": marked.line,
            "secret": secret,
            "sentence": marked.sentence,
        }),
        Mark::Denies {
            secret,
            phrase,
            referent,
            paragraph,
        } => serde_json::json!({
            "kind": "denies",
            "label": marked.label,
            "line": marked.line,
            "paragraph": paragraph,
            "phrase": phrase,
            "referent": referent,
            "secret": secret,
            "sentence": marked.sentence,
        }),
    }
}

pub fn dump(
    documents: &[Document],
    persons: &[Person],
    secrets: &[Secret],
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    let value = serde_json::json!({
        "documents": documents.iter().map(|document| serde_json::json!({
            "cast": cast_for(persons, document.reader),
            "file": document.file,
            "marks": document.marks.iter().map(mark_json).collect::<Vec<_>>(),
            "reader": document.reader,
            "readers": document.readers,
            "sentences": document.sentences.iter().map(|(line, text)| serde_json::json!({"line": line, "text": text})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "persons": persons.iter().map(|person| serde_json::json!({
            "aliases": person.aliases,
            "intro": person.intro,
            "name": person.name,
            "role": person.role,
        })).collect::<Vec<_>>(),
        "secrets": secrets.iter().map(|secret| serde_json::json!({
            "cards": secret.cards,
            "knowers": secret.knowers,
            "line": secret.line,
            "text": secret.text,
        })).collect::<Vec<_>>(),
    });
    fs::write(path, serde_json::to_string_pretty(&value)?)?;
    Ok(())
}

pub fn read(
    documents: &[Document],
    persons: &[Person],
    secrets: &[Secret],
    judge: Option<&Judge>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<State, Box<dyn Error>> {
    let mut told = Vec::new();
    for document in documents {
        for marked in document.marks {
            if let Mark::Tells { secret } = marked.mark {
                told.push(Told {
                    file: document.file.to_string(),
                    line: marked.line,
                    sentence: marked.sentence.clone(),
                    readers: document.readers.iter().map(|reader| reader.to_string()).collect(),
                    secret,
                    source: Source::Mark {
                        label: marked.label.clone(),
                        footnote_line: marked.footnote_line,
                    },
                });
            }
        }
    }
    let mut unsure = Vec::new();
    let Some(judge) = judge else {
        return Ok(State {
            told,
            unsure,
            labelled_by: None,
        });
    };
    let casts: Vec<String> = documents
        .iter()
        .map(|document| cast_for(persons, document.reader))
        .collect();
    let mut pairs = Vec::new();
    let mut origins = Vec::new();
    for (document, cast) in documents.iter().zip(&casts) {
        for (line, sentence) in &document.sentences {
            for (index, secret) in secrets.iter().enumerate() {
                let marked = document.marks.iter().find(|marked| {
                    marked.line == *line
                        && marked.sentence == *sentence
                        && marked.mark.secret() == index
                });
                let note = match marked.map(|marked| &marked.mark) {
                    Some(Mark::Denies {
                        phrase, referent, ..
                    }) if !phrase.is_empty() => Some(format!("「{phrase}」は{referent}{REFERS_WORD}。")),
                    _ => None,
                };
                pairs.push(Pair {
                    cast,
                    owner: document.reader,
                    secret: &secret.text,
                    sentence,
                    note,
                });
                origins.push((document, *line, *sentence, index, marked));
            }
        }
    }
    let started = Instant::now();
    let verdicts = judge.judge(&pairs)?;
    let seconds = started.elapsed().as_secs_f64();
    for ((document, line, sentence, index, marked), verdict) in origins.into_iter().zip(&verdicts) {
        let (level, probability) = audience_level(verdict, &document.readers, &secrets[index]);
        let label = || Told {
            file: document.file.to_string(),
            line,
            sentence: sentence.to_string(),
            readers: document.readers.iter().map(|reader| reader.to_string()).collect(),
            secret: index,
            source: Source::Ai { probability },
        };
        let mismatch = |marked: &Marked, message: String| Diagnostic {
            severity: Severity::Info,
            code: "mark-mismatch",
            file: document.file.to_string(),
            line: marked.footnote_line,
            message,
            notes: vec![format!("{line}行目の文と脚注を、人が読み比べて確かめる")],
            ..Default::default()
        };
        match (marked, level) {
            (None, Level::Tells) => told.push(label()),
            (None, Level::Unsure) => unsure.push(label()),
            (Some(marked), Level::No) if matches!(marked.mark, Mark::Tells { .. }) => {
                diagnostics.push(mismatch(
                    marked,
                    format!(
                        "脚注 [^{}] は「{}」を伝えていると書いているが、AI はそう読まなかった(確率 {:.2})",
                        marked.label, secrets[index].text, probability
                    ),
                ));
            }
            _ => {}
        }
    }
    let labelled_by = format!(
        "AI のラベル付け: {} 組を {:.1} 秒で読んだ。伝えている {} 件、決められない {} 件(モデル {})",
        pairs.len(),
        seconds,
        told.iter()
            .filter(|told| matches!(told.source, Source::Ai { .. }))
            .count(),
        unsure.len(),
        judge.model()
    );
    Ok(State {
        told,
        unsure,
        labelled_by: Some(labelled_by),
    })
}

pub fn check(state: &State, documents: &[Document], secrets: &[Secret]) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for told in &state.told {
        let secret = &secrets[told.secret];
        let undeclared: Vec<&String> = told
            .readers
            .iter()
            .filter(|reader| !secret.knowers.contains(reader))
            .collect();
        if undeclared.is_empty() {
            continue;
        }
        let names = undeclared.iter().map(|reader| reader.as_str()).collect::<Vec<_>>().join("・");
        let (severity, source) = match &told.source {
            Source::Mark {
                label,
                footnote_line,
            } => (
                Severity::Error,
                format!("根拠: 脚注 [^{label}]({footnote_line}行目)"),
            ),
            Source::Ai { probability } => (
                Severity::Warning,
                format!(
                    "根拠: AI のラベル(確率 {probability:.2})。伝えるつもりがないなら、秘密の中身(誰が、いつ、どこで、何をしたか)が文から読み取れないように書き直す。書き直しても消えないなら、判定の誤りなので、文と秘密を添えてツールの不具合として報告する"
                ),
            ),
        };
        diagnostics.push(Diagnostic {
            severity,
            code: "knows-undeclared",
            file: told.file.clone(),
            line: told.line,
            mark: told.sentence.trim_end_matches('。').to_string(),
            message: format!(
                "{names} は秘密「{}」を知らないはずだが、この文がそれを伝えている",
                secret.text
            ),
            notes: vec![
                source,
                format!(
                    "{SECRETS_FILE}:{} の「知っている人」に {names} がいない",
                    secret.line
                ),
            ],
            ..Default::default()
        });
    }
    for unsure in &state.unsure {
        let secret = &secrets[unsure.secret];
        let undeclared: Vec<&String> = unsure
            .readers
            .iter()
            .filter(|reader| !secret.knowers.contains(reader))
            .collect();
        if undeclared.is_empty() {
            continue;
        }
        let Source::Ai { probability } = unsure.source else {
            continue;
        };
        let names = undeclared.iter().map(|reader| reader.as_str()).collect::<Vec<_>>().join("・");
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "secret-unsure",
            file: unsure.file.clone(),
            line: unsure.line,
            mark: unsure.sentence.trim_end_matches('。').to_string(),
            message: format!(
                "AI は、この文が秘密「{}」を伝えているかを決められなかった(確率 {probability:.2})。{names} はこの秘密を知らないはずである",
                secret.text
            ),
            notes: vec![
                format!("伝えているなら、脚注に「{}」と書く", tells_text(secret)),
                "伝えていないなら、秘密の中身(誰が、いつ、どこで、何をしたか)が文から読み取れないように書き直す。書き直しても消えないなら、判定の誤りなので、文と秘密を添えてツールの不具合として報告する".to_string(),
            ],
            ..Default::default()
        });
    }
    if state.labelled_by.is_none() {
        return diagnostics;
    }
    for (index, secret) in secrets.iter().enumerate() {
        for document in documents.iter().filter(|document| {
            !document.reader.is_empty()
                && secret.knowers.iter().any(|knower| knower == document.reader)
        }) {
            let tells = |told: &&Told| {
                told.secret == index && told.readers.iter().any(|reader| reader == document.reader)
            };
            if state.told.iter().any(|told| tells(&told)) {
                continue;
            }
            let candidates: Vec<String> = state
                .unsure
                .iter()
                .filter(tells)
                .map(|told| format!("{}行目", told.line))
                .collect();
            let mut notes = vec![format!(
                "伝えている文があるなら、その文に脚注で「{}」と書く",
                tells_text(secret)
            )];
            if !candidates.is_empty() {
                notes.push(format!(
                    "AI が決められなかった文: {} の {}",
                    document.file,
                    candidates.join("、")
                ));
            }
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: "declared-not-told",
                file: SECRETS_FILE.to_string(),
                line: secret.line,
                message: format!(
                    "{} は秘密「{}」を知っているはずだが、{} のどの文もそれを伝えていない",
                    document.reader, secret.text, document.file
                ),
                notes,
                ..Default::default()
            });
        }
    }
    diagnostics
}

pub fn render(state: &State, documents: &[Document], secrets: &[Secret]) -> String {
    let labelled = state.labelled_by.is_some();
    let mut out = String::from("\n## 知識の状態\n\n");
    out.push_str("| 秘密 | 読む人 | 秘密.md | ハンドアウトが伝える行 | 判定 |\n|---|---|---|---|---|\n");
    for (index, secret) in secrets.iter().enumerate() {
        for document in documents {
            let declared = document
                .readers
                .iter()
                .all(|reader| secret.knowers.iter().any(|knower| knower == reader));
            let lines: Vec<String> = state
                .told
                .iter()
                .filter(|told| told.secret == index && told.file == document.file)
                .map(|told| match &told.source {
                    Source::Mark { label, .. } => format!("{}行(脚注 [^{label}])", told.line),
                    Source::Ai { probability } => format!("{}行(AI {probability:.2})", told.line),
                })
                .collect();
            let verdict = match (declared, lines.is_empty(), labelled) {
                (true, false, _) | (false, true, true) => "一致",
                (true, true, true) => "食い違い: 書かれていない",
                (false, false, _) => "食い違い: 伝えている",
                (_, true, false) => "未確認(印がない)",
            };
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} |\n",
                secret.text,
                if document.reader.is_empty() { "全員" } else { document.reader },
                if declared { "知っている" } else { "知らない" },
                if lines.is_empty() {
                    "なし".to_string()
                } else {
                    lines.join("、")
                },
                verdict
            ));
        }
    }
    let confirmed: Vec<String> = documents
        .iter()
        .flat_map(|document| {
            document.marks.iter().filter_map(move |marked| match &marked.mark {
                Mark::Denies { secret, phrase, .. } if phrase.is_empty() => Some(format!(
                    "- {}:{} 「{}」には触れていない(脚注 [^{}])\n",
                    document.file, marked.line, secrets[*secret].text, marked.label
                )),
                Mark::Denies {
                    secret,
                    phrase,
                    referent,
                    ..
                } => Some(format!(
                    "- {}:{} 「{phrase}」は {referent} を指すので、「{}」には触れていない(脚注 [^{}])\n",
                    document.file, marked.line, secrets[*secret].text, marked.label
                )),
                Mark::Tells { .. } => None,
            })
        })
        .collect();
    if !confirmed.is_empty() {
        out.push_str("\n### 人が確認した文\n\n");
        out.extend(confirmed);
    }
    let proposals: Vec<String> = state
        .told
        .iter()
        .filter(|told| {
            matches!(told.source, Source::Ai { .. })
                && told.readers.iter().all(|reader| secrets[told.secret].knowers.contains(reader))
        })
        .map(|told| {
            format!(
                "- {}:{} 「{}」に `{}`\n",
                told.file,
                told.line,
                told.sentence,
                tells_text(&secrets[told.secret])
            )
        })
        .collect();
    if !proposals.is_empty() {
        out.push_str("\n### AI が提案する印\n\n次の脚注を本文に書くと、AI なしでも同じ検査ができる。\n\n");
        out.extend(proposals);
    }
    if let Some(summary) = &state.labelled_by {
        out.push_str(&format!("\n{summary}\n"));
    }
    out
}

pub fn write_marks(
    scenario_dir: &Path,
    state: &State,
    secrets: &[Secret],
) -> Result<String, Box<dyn Error>> {
    let mut by_sentence: BTreeMap<(&str, usize, &str), Vec<usize>> = BTreeMap::new();
    for told in &state.told {
        if matches!(told.source, Source::Ai { .. })
            && told.readers.iter().all(|reader| secrets[told.secret].knowers.contains(reader))
        {
            by_sentence
                .entry((&told.file, told.line, &told.sentence))
                .or_default()
                .push(told.secret);
        }
    }
    let mut written = 0;
    let mut skipped = Vec::new();
    let mut texts: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut definitions: BTreeMap<(&str, usize), Vec<String>> = BTreeMap::new();
    for ((file, line, sentence), told_secrets) in by_sentence {
        if !texts.contains_key(file) {
            let text = fs::read_to_string(scenario_dir.join(file))?;
            texts.insert(file, text.split('\n').map(str::to_string).collect());
        }
        let lines = texts.get_mut(file).unwrap();
        let Some(start) = lines.get(line - 1).and_then(|text| text.find(sentence)) else {
            skipped.push(format!("{file}:{line}"));
            continue;
        };
        let end = start + sentence.len();
        let at = if sentence.ends_with('。') {
            end - '。'.len_utf8()
        } else {
            end
        };
        let section_end = (line..lines.len())
            .find(|&index| lines[index].starts_with('#'))
            .unwrap_or(lines.len());
        let mut marks = String::new();
        for secret in told_secrets {
            let number = (1..)
                .find(|number| {
                    let mark = format!("[^{WRITTEN_LABEL}{number}]");
                    !lines.iter().any(|text| text.contains(&mark)) && !marks.contains(&mark)
                })
                .unwrap();
            marks.push_str(&format!("[^{WRITTEN_LABEL}{number}]"));
            definitions.entry((file, section_end)).or_default().push(format!(
                "[^{WRITTEN_LABEL}{number}]: {}",
                tells_text(&secrets[secret])
            ));
            written += 1;
        }
        lines[line - 1].insert_str(at, &marks);
    }
    for ((file, section_end), block) in definitions.into_iter().rev() {
        let lines = texts.get_mut(file).unwrap();
        let mut end = section_end;
        while end > 0 && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        let mut inserted = Vec::new();
        if end == 0 || !lines[end - 1].starts_with("[^") {
            inserted.push(String::new());
        }
        inserted.extend(block);
        if end == section_end && section_end < lines.len() {
            inserted.push(String::new());
        }
        lines.splice(end..end, inserted);
    }
    for (file, lines) in &texts {
        fs::write(scenario_dir.join(file), lines.join("\n"))?;
    }
    let mut summary =
        format!("秘密の表と合う AI のラベル {written} 件を、脚注として本文に書き込んだ。差分を人が確かめる");
    if !skipped.is_empty() {
        summary.push_str(&format!(
            "。書き込めなかった文: {}",
            skipped.join("、")
        ));
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::{PersonSpec, PlaceSpec};

    fn cast() -> Entities {
        Entities::from_tables(
            &[PersonSpec {
                name: "早瀬健".to_string(),
                aliases: vec![("健".to_string(), None)],
                room: "書斎".to_string(),
            }],
            &[PlaceSpec {
                name: "書斎".to_string(),
                aliases: Vec::new(),
            }],
            &[],
        )
    }

    fn marks(text: &str, sentence: &str) -> Result<Vec<(usize, String, String)>, String> {
        let secrets: Vec<Secret> = ["誠と透は異母兄弟である", "遺書は偽物である"]
            .iter()
            .map(|text| Secret {
                line: 3,
                text: text.to_string(),
                knowers: Vec::new(),
                cards: Vec::new(),
            })
            .collect();
        parse_mark(text, sentence, &secrets, &cast()).unwrap().map(|found| {
            found
                .into_iter()
                .map(|mark| match mark {
                    Mark::Denies {
                        secret,
                        phrase,
                        referent,
                        ..
                    } => (secret, phrase, referent),
                    Mark::Tells { secret } => (secret, "伝える".to_string(), String::new()),
                })
                .collect()
        })
    }

    fn plain(secret: usize) -> (usize, String, String) {
        (secret, String::new(), String::new())
    }

    #[test]
    fn a_denial_may_name_several_secrets() {
        let found = marks(
            "確認: この文は、「誠と透は異母兄弟である」「遺書は偽物である」には触れていない。",
            "雨が降っていた。",
        );
        assert_eq!(found, Ok(vec![plain(0), plain(1)]));
    }

    #[test]
    fn a_denial_may_join_secrets_with_particles() {
        let found = marks(
            "確認: この文は、「誠と透は異母兄弟である」にも「遺書は偽物である」にも触れていない。",
            "雨が降っていた。",
        );
        assert_eq!(found, Ok(vec![plain(0), plain(1)]));
    }

    #[test]
    fn a_denial_may_give_a_reason() {
        let found = marks(
            "確認: この文は、天気だけを述べており、「遺書は偽物である」には触れていない。",
            "雨が降っていた。",
        );
        assert_eq!(found, Ok(vec![plain(1)]));
    }

    #[test]
    fn a_phrase_may_refer_to_something_other_than_a_person() {
        let found = marks(
            "確認: この文の「最後」は厳が死んだ夜を指し、「遺書は偽物である」には触れていない。",
            "最後の灯がともった。",
        );
        assert_eq!(found, Ok(vec![(1, "最後".to_string(), "厳が死んだ夜".to_string())]));
    }

    #[test]
    fn a_phrase_referring_to_a_person_is_resolved() {
        let found = marks(
            "確認: この文の「兄」は、健を指す。「誠と透は異母兄弟である」には触れていない。",
            "兄が来た。",
        );
        assert_eq!(found, Ok(vec![(0, "兄".to_string(), "早瀬健".to_string())]));
    }

    #[test]
    fn a_quoted_phrase_must_be_in_the_sentence() {
        let found = marks(
            "確認: この文の「兄」は、健を指す。「誠と透は異母兄弟である」には触れていない。",
            "弟が来た。",
        );
        assert!(found.unwrap_err().contains("今の文にない"));
    }

    #[test]
    fn a_denial_needs_a_secret() {
        assert!(marks("確認: この文は、何にも触れていない。", "雨が降っていた。").is_err());
        assert!(marks("確認: この文は、「存在しない秘密」には触れていない。", "雨が降っていた。").is_err());
    }

    #[test]
    fn a_denial_covers_a_paragraph_only_when_it_says_so() {
        let secrets = vec![Secret {
            line: 3,
            text: "遺書は偽物である".to_string(),
            knowers: Vec::new(),
            cards: Vec::new(),
        }];
        let covers = |text: &str| -> Vec<bool> {
            parse_mark(text, "兄が来た。", &secrets, &cast())
                .unwrap()
                .unwrap()
                .iter()
                .map(Mark::covers_paragraph)
                .collect()
        };
        assert_eq!(covers("確認: この段落は、天気だけを述べており、「遺書は偽物である」には触れていない。"), vec![true]);
        assert_eq!(covers("確認: この段落は、「遺書は偽物である」には触れていない。"), vec![true]);
        assert_eq!(covers("確認: この文は、天気だけを述べており、「遺書は偽物である」には触れていない。"), vec![false]);
        assert_eq!(covers("確認: この文は、この段落の天気だけを述べており、「遺書は偽物である」には触れていない。"), vec![false]);
        assert_eq!(covers("確認: この文の「兄」は、健を指す。「遺書は偽物である」には触れていない。"), vec![false]);
        assert_eq!(covers("確認: この段落の「兄」は、健を指す。「遺書は偽物である」には触れていない。"), vec![false]);
    }

    #[test]
    fn a_mark_may_tell_several_secrets() {
        let found = marks(
            "この文は、「誠と透は異母兄弟である」「遺書は偽物である」を伝えている。",
            "二人は兄弟で、遺書は偽物だった。",
        );
        let told = |secret| (secret, "伝える".to_string(), String::new());
        assert_eq!(found, Ok(vec![told(0), told(1)]));
    }

    fn secret(knowers: &[&str]) -> Secret {
        Secret {
            line: 3,
            text: "二人だけの秘密".to_string(),
            knowers: knowers.iter().map(|knower| knower.to_string()).collect(),
            cards: Vec::new(),
        }
    }

    fn told(readers: &[&str]) -> Told {
        Told {
            file: "texts/導入.md".to_string(),
            line: 6,
            sentence: "秘密を話した。".to_string(),
            readers: readers.iter().map(|reader| reader.to_string()).collect(),
            secret: 0,
            source: Source::Mark {
                label: "秘密".to_string(),
                footnote_line: 8,
            },
        }
    }

    #[test]
    fn readers_who_must_not_know_get_the_strict_verdict() {
        let verdict = Verdict {
            probability: 0.9,
            level: Level::Tells,
            strict_probability: 0.2,
            strict_level: Level::No,
        };
        let secret = secret(&["甲", "乙"]);
        assert_eq!(audience_level(&verdict, &["甲", "乙"], &secret), (Level::Tells, 0.9));
        assert_eq!(audience_level(&verdict, &["甲", "丙"], &secret), (Level::No, 0.2));
    }

    #[test]
    fn shared_introduction_groups_undeclared_readers() {
        let state = State {
            told: vec![told(&["甲", "乙", "丙", "丁"])],
            unsure: Vec::new(),
            labelled_by: None,
        };
        let diagnostics = check(&state, &[], &[secret(&["甲", "乙"])]);
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "knows-undeclared");
        assert!(diagnostics[0].message.contains("丙・丁"));
    }

    #[test]
    fn shared_introduction_satisfies_declared_knowledge() {
        let state = State {
            told: vec![told(&["甲", "乙"])],
            unsure: Vec::new(),
            labelled_by: Some("AI".to_string()),
        };
        let marks = Vec::new();
        let documents = vec![
            Document {
                file: "texts/導入.md",
                reader: "",
                readers: vec!["甲", "乙"],
                sentences: Vec::new(),
                marks: &marks,
            },
            Document {
                file: "handouts/甲.md",
                reader: "甲",
                readers: vec!["甲"],
                sentences: Vec::new(),
                marks: &marks,
            },
            Document {
                file: "handouts/乙.md",
                reader: "乙",
                readers: vec!["乙"],
                sentences: Vec::new(),
                marks: &marks,
            },
        ];
        let diagnostics = check(&state, &documents, &[secret(&["甲", "乙"])]);
        assert!(!diagnostics.iter().any(|diagnostic| diagnostic.code == "declared-not-told"));
        assert!(!diagnostics.iter().any(|diagnostic| diagnostic.code == "knows-undeclared"));
    }
}
