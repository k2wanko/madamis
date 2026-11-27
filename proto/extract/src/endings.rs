use crate::check::{Diagnostic, Severity};
use crate::md;
use crate::scenario;
use std::error::Error;
use std::fs;
use std::path::Path;

const NOMINATED: &str = "犯人が指名された";
const ESCAPED: &str = "犯人が逃げ切った";
const SEPARATOR: char = '、';

#[derive(Clone, Copy, Debug, PartialEq)]
enum Term {
    Nominated(bool),
    Action(usize, bool),
}

pub struct Endings {
    pub diagnostics: Vec<Diagnostic>,
    pub proved: Option<String>,
}

fn split_terms(value: &str) -> Vec<&str> {
    let mut terms = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (index, character) in value.char_indices() {
        match character {
            '「' => depth += 1,
            '」' if depth > 0 => depth -= 1,
            SEPARATOR if depth == 0 => {
                terms.push(value[start..index].trim());
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    terms.push(value[start..].trim());
    terms
}

fn parse_term(text: &str, actions: &[String]) -> Result<Term, String> {
    match text {
        NOMINATED => return Ok(Term::Nominated(true)),
        ESCAPED => return Ok(Term::Nominated(false)),
        _ => {}
    }
    let rest = text
        .strip_prefix("アクション「")
        .ok_or_else(|| format!("「{text}」は、読める条件ではない"))?;
    let (name, succeeded) = match (rest.strip_suffix("」が成功した"), rest.strip_suffix("」が失敗した")) {
        (Some(name), _) => (name, true),
        (_, Some(name)) => (name, false),
        _ => return Err(format!("「{text}」は、読める条件ではない")),
    };
    match actions.iter().position(|action| action == name) {
        Some(index) => Ok(Term::Action(index, succeeded)),
        None => Err(format!("アクション「{name}」が {} にない", scenario::ACTIONS_FILE)),
    }
}

fn combination_text(code: usize, actions: &[String]) -> String {
    let mut parts = vec![match code & 1 == 1 {
        true => NOMINATED.to_string(),
        false => ESCAPED.to_string(),
    }];
    for (index, action) in actions.iter().enumerate() {
        let word = match code >> (index + 1) & 1 == 1 {
            true => "成功した",
            false => "失敗した",
        };
        parts.push(format!("アクション「{action}」が{word}"));
    }
    parts.join(&SEPARATOR.to_string())
}

fn holds(terms: &[Term], code: usize) -> bool {
    terms.iter().all(|term| match term {
        Term::Nominated(nominated) => (code & 1 == 1) == *nominated,
        Term::Action(index, succeeded) => (code >> (index + 1) & 1 == 1) == *succeeded,
    })
}

pub fn check(scenario_dir: &Path, actions: &[String]) -> Result<Endings, Box<dyn Error>> {
    let texts_dir = scenario_dir.join("texts");
    let mut files: Vec<String> = match fs::read_dir(&texts_dir) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".md"))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    files.sort();
    let mut diagnostics = Vec::new();
    let mut endings = Vec::new();
    let mut conditions: Vec<Vec<Term>> = Vec::new();
    for name in files {
        let file = format!("texts/{name}");
        let doc = md::load(&scenario_dir.join(&file))?;
        let at = doc.front_matter.iter().find(|(_, key, _)| key == "at");
        if !at.is_some_and(|(_, _, value)| value == "end") {
            continue;
        }
        endings.push((file.clone(), at.map(|(line, _, _)| *line).unwrap_or(1)));
        let Some((line, _, value)) = doc.front_matter.iter().find(|(_, key, _)| key == "when") else {
            continue;
        };
        let parsed: Result<Vec<Term>, (String, String)> = split_terms(value)
            .into_iter()
            .map(|term| parse_term(term, actions).map_err(|reason| (term.to_string(), reason)))
            .collect();
        match parsed {
            Ok(terms) => conditions.push(terms),
            Err((term, reason)) => diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "ending-unreadable",
                file,
                line: *line,
                message: format!("when「{value}」を読めない"),
                mark: term,
                notes: vec![reason],
                help: vec![format!(
                    "when は「{NOMINATED}」か「{ESCAPED}」と書く。アクションの結果は「アクション「名前」が成功した」か「アクション「名前」が失敗した」と書く。複数の条件は「{SEPARATOR}」でつなぐ"
                )],
                ..Default::default()
            }),
        }
    }
    if endings.is_empty() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "ending-missing",
            file: "texts".to_string(),
            line: 1,
            message: "投票のあとに読む文書がない".to_string(),
            help: vec!["texts/*.md の front matter に at: end と書く".to_string()],
            ..Default::default()
        });
        return Ok(Endings {
            diagnostics,
            proved: None,
        });
    }
    if conditions.is_empty() {
        return Ok(Endings {
            diagnostics,
            proved: None,
        });
    }
    let total = 1usize << (actions.len() + 1);
    let missing: Vec<usize> = (0..total)
        .filter(|code| !conditions.iter().any(|terms| holds(terms, *code)))
        .collect();
    for code in &missing {
        let combination = combination_text(*code, actions);
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "ending-missing",
            file: endings[0].0.clone(),
            line: endings[0].1,
            message: format!("エンディングの分岐「{combination}」を読む文書がない"),
            help: vec![format!("at: end の文書に when: {combination} と書く")],
            ..Default::default()
        });
    }
    let proved = match (missing.is_empty(), actions.is_empty()) {
        (true, false) => Some(format!(
            "エンディングは、投票とアクションの結果の組み合わせ {total} 通りをすべて覆う"
        )),
        _ => None,
    };
    Ok(Endings { diagnostics, proved })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Severity;
    use std::fs;
    use std::path::PathBuf;

    fn scenario(name: &str, documents: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mdm-endings-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("texts")).unwrap();
        for (file, text) in documents {
            fs::write(dir.join("texts").join(file), text).unwrap();
        }
        dir
    }

    fn doc(when: Option<&str>) -> String {
        match when {
            Some(when) => format!("---\nat: end\nwhen: {when}\n---\n# 結末\n"),
            None => "---\nat: end\n---\n# 結末\n".to_string(),
        }
    }

    fn actions() -> Vec<String> {
        vec!["遺言の差し押さえ".to_string()]
    }

    #[test]
    fn invalid_branch_is_unreadable() {
        let dir = scenario(
            "invalid",
            &[("結末.md", "---\nat: end\nwhen: 全員が帰った\n---\n# 結末\n")],
        );
        let diagnostics = check(&dir, &[]).unwrap().diagnostics;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "ending-unreadable");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert!(diagnostics[0].help[0].contains("犯人が指名された"));
        assert!(diagnostics[0].help[0].contains("犯人が逃げ切った"));
        assert!(diagnostics[0].help[0].contains("アクション「名前」が成功した"));
    }

    #[test]
    fn one_branch_reports_the_missing_branch() {
        let dir = scenario(
            "one",
            &[("成功.md", "---\nat: end\nwhen: 犯人が指名された\n---\n# 成功\n")],
        );
        let diagnostics = check(&dir, &[]).unwrap().diagnostics;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "ending-missing");
        assert_eq!(diagnostics[0].severity, Severity::Error);
        assert!(diagnostics[0].message.contains("犯人が逃げ切った"));
    }

    #[test]
    fn no_ending_warns() {
        let dir = scenario("none", &[("導入.md", "---\nat: start\n---\n# 導入\n")]);
        let diagnostics = check(&dir, &[]).unwrap().diagnostics;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "ending-missing");
        assert_eq!(diagnostics[0].severity, Severity::Warning);
        assert!(diagnostics[0].message.contains("投票のあとに読む文書がない"));
    }

    #[test]
    fn unbranched_ending_is_valid() {
        let dir = scenario("plain", &[("真相.md", "---\nat: end\n---\n# 真相\n")]);
        assert!(check(&dir, &[]).unwrap().diagnostics.is_empty());
    }

    #[test]
    fn both_branches_are_valid() {
        let dir = scenario(
            "both",
            &[
                ("成功.md", "---\nat: end\nwhen: 犯人が指名された\n---\n# 成功\n"),
                ("失敗.md", "---\nat: end\nwhen: 犯人が逃げ切った\n---\n# 失敗\n"),
            ],
        );
        let checked = check(&dir, &[]).unwrap();
        assert!(checked.diagnostics.is_empty());
        assert!(checked.proved.is_none());
    }

    #[test]
    fn four_endings_cover_a_vote_and_an_action() {
        let dir = scenario(
            "four",
            &[
                ("a.md", &doc(Some("犯人が指名された、アクション「遺言の差し押さえ」が成功した"))),
                ("b.md", &doc(Some("犯人が指名された、アクション「遺言の差し押さえ」が失敗した"))),
                ("c.md", &doc(Some("犯人が逃げ切った、アクション「遺言の差し押さえ」が成功した"))),
                ("d.md", &doc(Some("犯人が逃げ切った、アクション「遺言の差し押さえ」が失敗した"))),
            ],
        );
        let checked = check(&dir, &actions()).unwrap();
        assert!(checked.diagnostics.is_empty());
        assert!(checked.proved.unwrap().contains("4 通り"));
    }

    #[test]
    fn a_missing_action_combination_is_named() {
        let dir = scenario(
            "three",
            &[
                ("a.md", &doc(Some("犯人が指名された、アクション「遺言の差し押さえ」が成功した"))),
                ("b.md", &doc(Some("犯人が指名された、アクション「遺言の差し押さえ」が失敗した"))),
                ("c.md", &doc(Some("犯人が逃げ切った、アクション「遺言の差し押さえ」が成功した"))),
            ],
        );
        let checked = check(&dir, &actions()).unwrap();
        assert_eq!(checked.diagnostics.len(), 1);
        assert_eq!(checked.diagnostics[0].code, "ending-missing");
        assert!(checked.diagnostics[0].message.contains("犯人が逃げ切った、アクション「遺言の差し押さえ」が失敗した"));
        assert!(checked.proved.is_none());
    }

    #[test]
    fn vote_only_endings_cover_every_action_result() {
        let dir = scenario(
            "vote-only",
            &[
                ("成功.md", &doc(Some("犯人が指名された"))),
                ("失敗.md", &doc(Some("犯人が逃げ切った"))),
            ],
        );
        let checked = check(&dir, &actions()).unwrap();
        assert!(checked.diagnostics.is_empty());
        assert!(checked.proved.unwrap().contains("4 通り"));
    }

    #[test]
    fn an_action_only_ending_leaves_the_vote_open() {
        let dir = scenario(
            "action-only",
            &[
                ("a.md", &doc(Some("アクション「遺言の差し押さえ」が成功した"))),
                ("b.md", &doc(Some("アクション「遺言の差し押さえ」が失敗した"))),
                ("c.md", &doc(None)),
            ],
        );
        let checked = check(&dir, &actions()).unwrap();
        assert!(checked.diagnostics.is_empty());
    }

    #[test]
    fn an_unknown_action_is_unreadable() {
        let dir = scenario(
            "unknown",
            &[("a.md", &doc(Some("アクション「存在しない」が成功した")))],
        );
        let diagnostics = check(&dir, &actions()).unwrap().diagnostics;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "ending-unreadable");
        assert!(diagnostics[0].notes[0].contains("存在しない"));
    }

    #[test]
    fn a_comma_inside_an_action_name_does_not_split() {
        let names = vec!["鍵、または扉".to_string()];
        let dir = scenario(
            "comma",
            &[
                ("a.md", &doc(Some("アクション「鍵、または扉」が成功した"))),
                ("b.md", &doc(Some("アクション「鍵、または扉」が失敗した"))),
            ],
        );
        let checked = check(&dir, &names).unwrap();
        assert!(checked.diagnostics.is_empty());
    }
}
