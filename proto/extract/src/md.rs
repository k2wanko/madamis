use std::error::Error;
use std::fs;
use std::path::Path;

pub struct Row {
    pub line: usize,
    pub cells: Vec<String>,
}

pub struct Table {
    pub heading: Option<String>,
    pub header: Vec<String>,
    pub header_line: usize,
    pub rows: Vec<Row>,
    pub malformed: Vec<(usize, String)>,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h == name)
    }
}

pub struct MermaidBlock {
    pub lines: Vec<(usize, String)>,
}

pub struct Doc {
    pub lines: Vec<String>,
    pub front_matter: Vec<(usize, String, String)>,
    pub tables: Vec<Table>,
    pub mermaid: Vec<MermaidBlock>,
}

pub fn split_cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                current.push('|');
                chars.next();
            }
            '|' => {
                cells.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        cells.push(current.trim().to_string());
    }
    cells
}

fn is_separator(line: &str) -> bool {
    let cells = split_cells(line);
    line.trim().starts_with('|')
        && !cells.is_empty()
        && cells.iter().all(|cell| {
            let core = cell.trim_matches(':');
            !core.is_empty() && core.chars().all(|c| c == '-')
        })
}

pub fn load(path: &Path) -> Result<Doc, Box<dyn Error>> {
    let source = fs::read_to_string(path)?;
    Ok(parse(&source))
}

pub fn parse(source: &str) -> Doc {
    let lines: Vec<String> = source.lines().map(|l| l.to_string()).collect();
    let mut front_matter = Vec::new();
    let mut tables = Vec::new();
    let mut mermaid = Vec::new();
    let mut heading: Option<String> = None;
    let mut index = 0;
    if lines.first().map(|l| l.trim()) == Some("---") {
        index = 1;
        while index < lines.len() && lines[index].trim() != "---" {
            if let Some((key, value)) = lines[index].split_once(':') {
                front_matter.push((index + 1, key.trim().to_string(), value.trim().to_string()));
            }
            index += 1;
        }
        index += 1;
    }
    while index < lines.len() {
        let trimmed = lines[index].trim();
        if let Some(fence) = trimmed.strip_prefix("```") {
            let is_mermaid = fence.trim() == "mermaid";
            let mut block = MermaidBlock { lines: Vec::new() };
            index += 1;
            while index < lines.len() && !lines[index].trim().starts_with("```") {
                block.lines.push((index + 1, lines[index].clone()));
                index += 1;
            }
            index += 1;
            if is_mermaid {
                mermaid.push(block);
            }
            continue;
        }
        if trimmed.starts_with('#') {
            heading = Some(trimmed.trim_start_matches('#').trim().to_string());
            index += 1;
            continue;
        }
        let starts_table = trimmed.starts_with('|')
            && lines.get(index + 1).is_some_and(|next| is_separator(next));
        if !starts_table {
            index += 1;
            continue;
        }
        let header = split_cells(trimmed);
        let mut table = Table {
            heading: heading.clone(),
            header,
            header_line: index + 1,
            rows: Vec::new(),
            malformed: Vec::new(),
        };
        index += 2;
        while index < lines.len() && lines[index].trim().starts_with('|') {
            let mut cells = split_cells(&lines[index]);
            if cells.len() > table.header.len() {
                table.malformed.push((
                    index + 1,
                    format!(
                        "列が {} 個ある(見出しは {} 個)",
                        cells.len(),
                        table.header.len()
                    ),
                ));
            } else {
                cells.resize(table.header.len(), String::new());
                table.rows.push(Row {
                    line: index + 1,
                    cells,
                });
            }
            index += 1;
        }
        tables.push(table);
    }
    Doc {
        lines,
        front_matter,
        tables,
        mermaid,
    }
}

pub struct MermaidEdge {
    pub line: usize,
    pub left: String,
    pub right: String,
    pub label: Option<String>,
    pub dotted: bool,
}

pub struct MermaidGraph {
    pub edges: Vec<MermaidEdge>,
    pub nodes: Vec<(usize, String)>,
    pub unparsed: Vec<(usize, String)>,
}

const LINK_OPERATORS: &[&str] = &["<-->", "-->", "---", "-.->", "-.-"];
const IGNORED_KEYWORDS: &[&str] = &[
    "flowchart",
    "graph",
    "subgraph",
    "end",
    "direction",
    "classDef",
    "class",
    "style",
    "linkStyle",
];

fn node_name(token: &str, labels: &mut Vec<(String, String)>) -> Option<String> {
    let token = token.trim().trim_end_matches(';').trim();
    if token.is_empty() {
        return None;
    }
    let open = token.find(['[', '(', '{']);
    let Some(open) = open else {
        if token.contains(char::is_whitespace) {
            return None;
        }
        return Some(
            labels
                .iter()
                .find(|(id, _)| id == token)
                .map(|(_, label)| label.clone())
                .unwrap_or_else(|| token.to_string()),
        );
    };
    let id = token[..open].trim().to_string();
    let label = token[open..]
        .trim_matches(|c| matches!(c, '[' | ']' | '(' | ')' | '{' | '}'))
        .trim_matches('"')
        .trim()
        .to_string();
    if id.is_empty() || label.is_empty() {
        return None;
    }
    labels.retain(|(existing, _)| *existing != id);
    labels.push((id, label.clone()));
    Some(label)
}

pub fn parse_flowchart(block: &MermaidBlock) -> MermaidGraph {
    let mut graph = MermaidGraph {
        edges: Vec::new(),
        nodes: Vec::new(),
        unparsed: Vec::new(),
    };
    let mut labels: Vec<(String, String)> = Vec::new();
    for (line, raw) in &block.lines {
        let text = raw.trim();
        if text.is_empty() || text.starts_with("%%") {
            continue;
        }
        let first_word = text.split_whitespace().next().unwrap_or("");
        if IGNORED_KEYWORDS.contains(&first_word) {
            continue;
        }
        let operator = LINK_OPERATORS
            .iter()
            .filter_map(|op| text.find(op).map(|position| (position, *op)))
            .min_by_key(|(position, op)| (*position, std::cmp::Reverse(op.len())));
        let Some((position, operator)) = operator else {
            match node_name(text, &mut labels) {
                Some(name) => graph.nodes.push((*line, name)),
                None => graph.unparsed.push((*line, text.to_string())),
            }
            continue;
        };
        let left = node_name(&text[..position], &mut labels);
        let rest = text[position + operator.len()..].trim();
        let (label, right_text) = match rest.strip_prefix('|') {
            Some(after) => match after.split_once('|') {
                Some((label, right)) => (Some(label.trim().to_string()), right),
                None => (None, ""),
            },
            None => (None, rest),
        };
        let right = node_name(right_text, &mut labels);
        match (left, right) {
            (Some(left), Some(right)) => graph.edges.push(MermaidEdge {
                line: *line,
                left,
                right,
                label,
                dotted: operator.starts_with("-."),
            }),
            _ => graph.unparsed.push((*line, text.to_string())),
        }
    }
    graph
}
