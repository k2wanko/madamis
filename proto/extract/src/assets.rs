use crate::check::{Diagnostic, Severity};
use crate::scenario::CARDS_FILE;
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

const LIST: &str = "assets/images.tsv";
const COVER: &str = "assets/cover.png";
const CARDS_DIR: &str = "assets/cards";
const PERSONS_DIR: &str = "assets/persons";

fn images(dir: &Path) -> Result<Option<Vec<String>>, Box<dyn Error>> {
    match fs::read_dir(dir) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.ends_with(".png"))
                .collect();
            names.sort();
            Ok(Some(names))
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn named<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    path.strip_prefix(dir)?.strip_prefix('/')?.strip_suffix(".png")
}

fn error(code: &'static str, file: &str, line: usize, message: String, mark: &str, help: String) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code,
        file: file.to_string(),
        line,
        message,
        mark: mark.to_string(),
        help: vec![help],
        ..Default::default()
    }
}

pub fn check(
    scenario_dir: &Path,
    persons: &[&str],
    cards: &[(&str, usize)],
) -> Result<Vec<Diagnostic>, Box<dyn Error>> {
    let mut diagnostics = Vec::new();
    let card_images = images(&scenario_dir.join(CARDS_DIR))?;
    let person_images = images(&scenario_dir.join(PERSONS_DIR))?;
    let generated = card_images.is_some() || person_images.is_some();
    let list = match fs::read_to_string(scenario_dir.join(LIST)) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let mut listed: Vec<String> = Vec::new();
    for (index, row) in list.iter().flat_map(|text| text.lines()).enumerate() {
        let columns: Vec<&str> = row.split('\t').collect();
        let header = index == 0 && columns.get(1).is_some_and(|column| column.trim() == "パス");
        if row.trim().is_empty() || row.starts_with('#') || header {
            continue;
        }
        let line = index + 1;
        if columns.len() < 3 || columns[2].trim().is_empty() {
            diagnostics.push(error(
                "asset-unreadable",
                LIST,
                line,
                "画像の一覧の行を読めない".to_string(),
                "",
                "優先度、パス、プロンプトを、タブで区切って書く".to_string(),
            ));
            continue;
        }
        let path = columns[1].trim();
        let known = path == COVER
            || named(path, PERSONS_DIR).is_some_and(|name| persons.contains(&name))
            || named(path, CARDS_DIR).is_some_and(|name| cards.iter().any(|(card, _)| *card == name));
        if !known {
            diagnostics.push(error(
                "asset-unknown",
                LIST,
                line,
                format!("画像「{path}」に対応するカードも人物もない"),
                path,
                format!("パスは {COVER}、{PERSONS_DIR}/<人物の名前>.png、{CARDS_DIR}/<カードの名前>.png のどれかにする"),
            ));
            continue;
        }
        if generated && !scenario_dir.join(path).is_file() {
            diagnostics.push(error(
                "asset-missing",
                LIST,
                line,
                format!("画像「{path}」がない"),
                path,
                "この行のプロンプトで画像を作り、このパスに置く".to_string(),
            ));
        }
        listed.push(path.to_string());
    }
    for (card, line) in cards {
        let path = format!("{CARDS_DIR}/{card}.png");
        if list.is_some() {
            if !listed.contains(&path) {
                diagnostics.push(error(
                    "asset-missing",
                    CARDS_FILE,
                    *line,
                    format!("カード「{card}」の画像が {LIST} にない"),
                    card,
                    format!("{LIST} に {path} の行を足す"),
                ));
            }
        } else if card_images.is_some() && !scenario_dir.join(&path).is_file() {
            diagnostics.push(error(
                "asset-missing",
                CARDS_FILE,
                *line,
                format!("カード「{card}」の画像がない"),
                card,
                format!("{path} を置く"),
            ));
        }
    }
    let card_names: Vec<&str> = cards.iter().map(|(card, _)| *card).collect();
    for (dir, names, known, kind) in [
        (CARDS_DIR, &card_images, &card_names[..], "カード"),
        (PERSONS_DIR, &person_images, persons, "人物"),
    ] {
        for name in names.iter().flatten() {
            if !known.contains(&name.trim_end_matches(".png")) {
                diagnostics.push(error(
                    "asset-unknown",
                    &format!("{dir}/{name}"),
                    1,
                    format!("画像「{dir}/{name}」に対応する{kind}がない"),
                    "",
                    format!("ファイル名を{kind}の名前に合わせるか、画像を消す"),
                ));
            }
        }
    }
    Ok(diagnostics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const PERSONS: [&str; 2] = ["霧見誠", "白石冴"];
    const CARDS: [(&str, usize); 2] = [("ワイングラス", 5), ("古い手紙", 6)];

    fn scenario(name: &str, list: Option<&str>, files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mdm-assets-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        if let Some(list) = list {
            fs::create_dir_all(dir.join("assets")).unwrap();
            fs::write(dir.join(LIST), list).unwrap();
        }
        for file in files {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "png").unwrap();
        }
        dir
    }

    fn codes(dir: &Path) -> Vec<(&'static str, String)> {
        check(dir, &PERSONS, &CARDS)
            .unwrap()
            .into_iter()
            .map(|diagnostic| (diagnostic.code, diagnostic.message))
            .collect()
    }

    const FULL: &str = "優先度\tパス\tプロンプト\n1\tassets/cover.png\ta mansion\n1\tassets/persons/霧見誠.png\ta man\n2\tassets/cards/ワイングラス.png\ta glass\n2\tassets/cards/古い手紙.png\ta letter\n";

    #[test]
    fn a_scenario_without_assets_is_valid() {
        assert!(codes(&scenario("none", None, &[])).is_empty());
    }

    #[test]
    fn a_complete_list_is_valid_before_the_images_are_made() {
        assert!(codes(&scenario("listed", Some(FULL), &[])).is_empty());
    }

    #[test]
    fn a_listed_image_must_name_a_card_or_a_person() {
        let list = format!("{FULL}2\tassets/cards/割れた皿.png\ta plate\n1\tassets/persons/誰か.png\ta person\n");
        let found = codes(&scenario("unknown", Some(&list), &[]));
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|(code, _)| *code == "asset-unknown"));
        assert!(found[0].1.contains("割れた皿"));
    }

    #[test]
    fn every_card_needs_a_row_in_the_list() {
        let list = FULL.replace("2\tassets/cards/古い手紙.png\ta letter\n", "");
        let found = codes(&scenario("unlisted", Some(&list), &[]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "asset-missing");
        assert!(found[0].1.contains("古い手紙"));
    }

    #[test]
    fn a_row_without_a_prompt_is_unreadable() {
        let list = FULL.replace("\ta glass", "");
        let found = codes(&scenario("unreadable", Some(&list), &[]));
        assert_eq!(found[0].0, "asset-unreadable");
    }

    #[test]
    fn once_images_exist_every_listed_image_must_exist() {
        let found = codes(&scenario(
            "partial",
            Some(FULL),
            &["assets/cover.png", "assets/persons/霧見誠.png", "assets/cards/ワイングラス.png"],
        ));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "asset-missing");
        assert!(found[0].1.contains("古い手紙"));
    }

    #[test]
    fn a_complete_set_of_images_is_valid() {
        let found = codes(&scenario(
            "complete",
            Some(FULL),
            &[
                "assets/cover.png",
                "assets/persons/霧見誠.png",
                "assets/cards/ワイングラス.png",
                "assets/cards/古い手紙.png",
            ],
        ));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn an_image_without_a_card_is_unknown() {
        let found = codes(&scenario(
            "orphan",
            None,
            &["assets/cards/ワイングラス.png", "assets/cards/古い手紙.png", "assets/cards/余分.png"],
        ));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "asset-unknown");
        assert!(found[0].1.contains("余分"));
    }

    #[test]
    fn without_a_list_a_card_image_folder_must_cover_every_card() {
        let found = codes(&scenario("folder", None, &["assets/cards/ワイングラス.png"]));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "asset-missing");
        assert!(found[0].1.contains("古い手紙"));
    }
}
