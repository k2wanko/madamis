use std::error::Error;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Sentence {
    pub line: usize,
    pub paragraph: usize,
    pub section: usize,
    pub text: String,
    pub oracle_labels: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FootnoteDef {
    pub label: String,
    pub line: usize,
    pub section: usize,
    pub text: String,
}

#[derive(Debug)]
pub struct Handout {
    pub file: String,
    pub character: String,
    pub sentences: Vec<Sentence>,
    pub footnotes: Vec<FootnoteDef>,
}

struct Block {
    paragraph: usize,
    section: usize,
    chars: Vec<(char, usize)>,
}

pub fn load_handout(path: &Path) -> Result<Handout, Box<dyn Error>> {
    let file = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let source = fs::read_to_string(path)?;
    let lines: Vec<&str> = source.lines().collect();
    let mut character = String::new();
    let mut body_start = 0;
    if lines.first().map(|l| l.trim()) == Some("---") {
        for (index, line) in lines.iter().enumerate().skip(1) {
            if line.trim() == "---" {
                body_start = index + 1;
                break;
            }
            if let Some(value) = line.trim().strip_prefix("character:") {
                character = value.trim().to_string();
            }
        }
    }
    let (blocks, footnotes) = collect_blocks(&lines, body_start);
    let mut sentences = Vec::new();
    for block in blocks {
        sentences.extend(split_block(&block));
    }
    Ok(Handout {
        file,
        character,
        sentences,
        footnotes,
    })
}

pub fn footnote_definition(line: &str, line_number: usize) -> Option<FootnoteDef> {
    let rest = line.strip_prefix("[^")?;
    let (label, text) = rest.split_once("]:")?;
    Some(FootnoteDef {
        label: label.to_string(),
        line: line_number,
        section: 0,
        text: text.trim().to_string(),
    })
}

pub fn split_text(text: &str, line: usize) -> Vec<Sentence> {
    split_block(&Block {
        paragraph: 0,
        section: 0,
        chars: text.chars().map(|c| (c, line)).collect(),
    })
}

fn collect_blocks(lines: &[&str], body_start: usize) -> (Vec<Block>, Vec<FootnoteDef>) {
    let mut footnotes: Vec<FootnoteDef> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut paragraph = 0;
    let mut section = 0;
    let mut open: Option<Block> = None;
    let mut fenced = false;
    let flush = |open: &mut Option<Block>, blocks: &mut Vec<Block>| {
        if let Some(block) = open.take() {
            blocks.push(block);
        }
    };
    for (index, raw) in lines.iter().enumerate().skip(body_start) {
        let line_number = index + 1;
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            fenced = !fenced;
            flush(&mut open, &mut blocks);
            continue;
        }
        if fenced {
            continue;
        }
        if trimmed.starts_with('#') {
            section += 1;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('|') {
            flush(&mut open, &mut blocks);
            continue;
        }
        if let Some(definition) = footnote_definition(trimmed, line_number) {
            flush(&mut open, &mut blocks);
            footnotes.push(FootnoteDef {
                section,
                ..definition
            });
            continue;
        }
        let (content, starts_new_block) = match trimmed.strip_prefix("- ") {
            Some(item) => (item, true),
            None => (trimmed, false),
        };
        if starts_new_block {
            flush(&mut open, &mut blocks);
        }
        let block = open.get_or_insert_with(|| {
            paragraph += 1;
            Block {
                paragraph,
                section,
                chars: Vec::new(),
            }
        });
        for c in content.chars() {
            block.chars.push((c, line_number));
        }
    }
    flush(&mut open, &mut blocks);
    (blocks, footnotes)
}

struct Stripped {
    chars: Vec<(char, usize)>,
    labels: Vec<(usize, String)>,
}

fn strip_footnotes(chars: &[(char, usize)]) -> Stripped {
    let mut out = Vec::with_capacity(chars.len());
    let mut labels = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].0 == '['
            && chars.get(i + 1).map(|c| c.0) == Some('^')
            && let Some(close) = chars[i + 2..].iter().position(|c| c.0 == ']')
        {
            let label: String = chars[i + 2..i + 2 + close].iter().map(|c| c.0).collect();
            labels.push((out.len(), label));
            i += 2 + close + 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    Stripped { chars: out, labels }
}

fn split_block(block: &Block) -> Vec<Sentence> {
    let stripped = strip_footnotes(&block.chars);
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, (c, _)) in stripped.chars.iter().enumerate() {
        match c {
            '「' | '『' => depth += 1,
            '」' | '』' => depth = (depth - 1).max(0),
            '。' if depth == 0 => {
                ranges.push((start, index + 1));
                start = index + 1;
            }
            _ => {}
        }
    }
    if start < stripped.chars.len() {
        ranges.push((start, stripped.chars.len()));
    }
    let mut sentences: Vec<Sentence> = Vec::new();
    for (start, end) in ranges {
        let text: String = stripped.chars[start..end].iter().map(|c| c.0).collect();
        let trimmed = text.trim();
        let labels: Vec<String> = stripped
            .labels
            .iter()
            .filter(|(position, _)| *position > start && *position <= end)
            .map(|(_, label)| label.clone())
            .collect();
        if trimmed.is_empty() || is_parenthetical_only(trimmed) {
            if let Some(previous) = sentences.last_mut() {
                previous.oracle_labels.extend(labels);
            }
            continue;
        }
        let first_visible = stripped.chars[start..end]
            .iter()
            .find(|c| !c.0.is_whitespace())
            .map(|c| c.1)
            .unwrap_or(stripped.chars[start].1);
        sentences.push(Sentence {
            line: first_visible,
            paragraph: block.paragraph,
            section: block.section,
            text: trimmed.to_string(),
            oracle_labels: labels,
        });
    }
    sentences
}

fn is_parenthetical_only(text: &str) -> bool {
    let starts = text.starts_with('(') || text.starts_with('（');
    let ends = text.ends_with(')') || text.ends_with('）');
    starts && ends
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(text: &str) -> Vec<(String, Vec<String>)> {
        split_text(text, 1)
            .into_iter()
            .map(|sentence| (sentence.text, sentence.oracle_labels))
            .collect()
    }

    #[test]
    fn a_footnote_before_the_period_belongs_to_the_sentence() {
        assert_eq!(
            labels("犯人を当てる[^目的]。(5 点)"),
            vec![("犯人を当てる。".to_string(), vec!["目的".to_string()])]
        );
    }

    #[test]
    fn a_footnote_after_the_points_belongs_to_the_sentence_before() {
        assert_eq!(
            labels("犯人を当てる。(5 点)[^目的]"),
            vec![("犯人を当てる。".to_string(), vec!["目的".to_string()])]
        );
    }

    #[test]
    fn a_footnote_after_a_space_belongs_to_the_sentence_before() {
        assert_eq!(
            labels("雨が降っていた。 [^天気]"),
            vec![("雨が降っていた。".to_string(), vec!["天気".to_string()])]
        );
    }

    #[test]
    fn a_code_block_is_not_prose() {
        let lines = ["記録を読んだ。", "```text", "21:42 ドームが回った。", "```", "誰も口を開かなかった。"];
        let (blocks, _) = collect_blocks(&lines, 0);
        let texts: Vec<String> = blocks
            .iter()
            .map(|block| block.chars.iter().map(|(c, _)| *c).collect())
            .collect();
        assert_eq!(texts, vec!["記録を読んだ。", "誰も口を開かなかった。"]);
    }
}
