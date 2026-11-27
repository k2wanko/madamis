use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const WORKERS: usize = 8;
const ALIAS_MARK: &str = "別名: ";
const PUNCTUATION: [char; 22] = [
    '、', '。', ',', '.', '!', '?', '「', '」', '『', '』', '(', ')', '[', ']', ':', ';', '・', '~', '〜', '-', '—', '…',
];
const HEDGES: [&str; 11] = [
    "とされ",
    "という噂",
    "という話",
    "とのこと",
    "らしい",
    "かもしれ",
    "だろう",
    "ではないか",
    "疑",
    "思い込",
    "はず",
];

#[derive(Deserialize)]
struct Gate {
    weights: Vec<f64>,
    bias: f64,
    coverage: f64,
    hedge: f64,
    threshold: f64,
    review_threshold: f64,
}

#[derive(Deserialize)]
struct Probe {
    model: String,
    template: String,
    weights: Vec<f64>,
    bias: f64,
    threshold: f64,
    review_threshold: f64,
    scale: f64,
    offset: f64,
    #[serde(default)]
    gate: Option<Gate>,
}

#[derive(Deserialize)]
struct Embedded {
    embedding: Vec<Vec<f64>>,
}

pub struct Pair<'a> {
    pub cast: &'a str,
    pub owner: &'a str,
    pub secret: &'a str,
    pub sentence: &'a str,
    pub note: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Level {
    Tells,
    Unsure,
    #[default]
    No,
}

#[derive(Clone, Copy, Default)]
pub struct Verdict {
    pub probability: f64,
    pub level: Level,
    pub strict_probability: f64,
    pub strict_level: Level,
}

#[derive(Clone, Copy, Default)]
struct Scored {
    verdict: Verdict,
    gate_dot: f64,
}

pub struct Judge {
    url: String,
    probe: Probe,
}

fn sigmoid(value: f64) -> f64 {
    1.0 / (1.0 + (-value).exp())
}

fn dot(weights: &[f64], state: &[f64]) -> f64 {
    weights.iter().zip(state).map(|(weight, value)| weight * value).sum()
}

fn level_of(score: f64, threshold: f64, review_threshold: f64) -> Level {
    if score >= threshold {
        Level::Tells
    } else if score >= review_threshold {
        Level::Unsure
    } else {
        Level::No
    }
}

impl Gate {
    fn apply(&self, gate_dot: f64, coverage: f64, hedge: f64, verdict: &mut Verdict) {
        let score = gate_dot + self.bias + self.coverage * coverage + self.hedge * hedge;
        verdict.strict_probability = sigmoid(score - self.threshold);
        verdict.strict_level = level_of(score, self.threshold, self.review_threshold);
    }
}

impl Judge {
    pub fn connect(url: &str, probe_file: &Path) -> Result<Judge, Box<dyn Error>> {
        let probe: Probe = serde_json::from_str(&fs::read_to_string(probe_file)?)?;
        Ok(Judge {
            url: url.trim_end_matches('/').to_string(),
            probe,
        })
    }

    pub fn model(&self) -> &str {
        &self.probe.model
    }

    fn score(&self, pair: &Pair) -> Result<Scored, String> {
        let note = pair
            .note
            .as_ref()
            .map(|note| format!("\n注記: {note}"))
            .unwrap_or_default();
        let prompt = self
            .probe
            .template
            .replace("{cast}", pair.cast)
            .replace("{owner}", pair.owner)
            .replace("{sentence}", pair.sentence)
            .replace("{secret}", pair.secret)
            .replace("{note}", &note);
        let body = serde_json::json!({"content": prompt, "embd_normalize": -1});
        let mut response: Vec<Embedded> = ureq::post(&format!("{}/embedding", self.url))
            .send_json(body)
            .map_err(|error| format!("判定器に接続できない({}): {error}", self.url))?
            .into_json()
            .map_err(|error| format!("判定器の応答を読めない: {error}"))?;
        let state = response
            .pop()
            .and_then(|mut item| item.embedding.pop())
            .ok_or("判定器の応答に内部状態がない")?;
        if state.len() != self.probe.weights.len() {
            return Err(format!(
                "内部状態が {} 次元で、分類器の {} 次元と合わない。モデルと分類器の組み合わせが違う",
                state.len(),
                self.probe.weights.len()
            ));
        }
        let gate_dot = match &self.probe.gate {
            Some(gate) if gate.weights.len() != state.len() => {
                return Err(format!(
                    "内部状態が {} 次元で、分類器の絞り込み側の {} 次元と合わない",
                    state.len(),
                    gate.weights.len()
                ));
            }
            Some(gate) => dot(&gate.weights, &state),
            None => 0.0,
        };
        let score = dot(&self.probe.weights, &state) + self.probe.bias;
        let probability = sigmoid(self.probe.scale * score + self.probe.offset);
        let level = level_of(score, self.probe.threshold, self.probe.review_threshold);
        Ok(Scored {
            verdict: Verdict {
                probability,
                level,
                strict_probability: probability,
                strict_level: level,
            },
            gate_dot,
        })
    }

    pub fn judge(&self, pairs: &[Pair]) -> Result<Vec<Verdict>, Box<dyn Error>> {
        let scored = Mutex::new(vec![Scored::default(); pairs.len()]);
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..WORKERS)
                .map(|_| {
                    scope.spawn(|| -> Result<(), String> {
                        loop {
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(pair) = pairs.get(index) else {
                                return Ok(());
                            };
                            let result = self.score(pair)?;
                            scored.lock().unwrap()[index] = result;
                        }
                    })
                })
                .collect();
            workers
                .into_iter()
                .try_for_each(|worker| worker.join().unwrap())
        })?;
        let mut scored = scored.into_inner().unwrap();
        if let Some(gate) = &self.probe.gate {
            for (item, (coverage, hedge)) in scored.iter_mut().zip(lexical_features(pairs)) {
                gate.apply(item.gate_dot, coverage, hedge, &mut item.verdict);
            }
        }
        Ok(scored.into_iter().map(|item| item.verdict).collect())
    }
}

struct People {
    surfaces: Vec<(Vec<char>, usize)>,
    names: Vec<String>,
}

fn normalize(text: &str) -> Vec<char> {
    text.chars()
        .filter(|character| !character.is_whitespace())
        .map(|character| match character {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(character as u32 - 0xFEE0).unwrap_or(character),
            _ => character,
        })
        .collect()
}

fn parse_people(cast: &str) -> People {
    let mut surfaces = Vec::new();
    let mut names = Vec::new();
    for (index, line) in cast.split('\n').enumerate() {
        let body = line.strip_prefix("- ").unwrap_or(line);
        let (name, rest) = body.split_once(": ").unwrap_or((body, ""));
        names.push(name.to_string());
        let mut entries = vec![name];
        if let Some(position) = rest.find(ALIAS_MARK) {
            entries.extend(rest[position + ALIAS_MARK.len()..].split('、'));
        }
        for entry in entries {
            let surface = normalize(entry);
            if !surface.is_empty() {
                surfaces.push((surface, index));
            }
        }
    }
    surfaces.sort_by_key(|(surface, _)| Reverse(surface.len()));
    People { surfaces, names }
}

fn occurrences(chars: &[char], target: &[char]) -> Vec<usize> {
    if target.is_empty() || chars.len() < target.len() {
        return Vec::new();
    }
    (0..=chars.len() - target.len())
        .filter(|start| &chars[*start..*start + target.len()] == target)
        .collect()
}

fn tokens(text: &str, people: &People, reader: Option<usize>) -> HashSet<String> {
    let chars = normalize(text);
    let mut taken = vec![false; chars.len()];
    let mut spans: HashMap<usize, String> = HashMap::new();
    let mut claim = |start: usize, width: usize, name: String, taken: &mut Vec<bool>| {
        if taken[start..start + width].iter().any(|used| *used) {
            return;
        }
        taken[start..start + width].iter_mut().for_each(|used| *used = true);
        spans.insert(start, name);
    };
    for (surface, index) in &people.surfaces {
        for start in occurrences(&chars, surface) {
            claim(start, surface.len(), format!("P{index}"), &mut taken);
        }
    }
    if let Some(index) = reader {
        let you: Vec<char> = "あなた".chars().collect();
        for start in occurrences(&chars, &you) {
            claim(start, you.len(), format!("P{index}"), &mut taken);
        }
    }
    let mut position = 0;
    while position < chars.len() {
        if chars[position].is_ascii_digit() {
            let mut end = position;
            while end < chars.len() && chars[end].is_ascii_digit() {
                end += 1;
            }
            let digits: String = chars[position..end].iter().collect();
            claim(position, end - position, format!("N{digits}"), &mut taken);
            position = end;
        } else {
            position += 1;
        }
    }
    let units: Vec<String> = chars
        .iter()
        .enumerate()
        .filter_map(|(position, character)| match spans.get(&position) {
            Some(name) => Some(name.clone()),
            None if !taken[position] => Some(character.to_string()),
            None => None,
        })
        .collect();
    let is_punctuation = |unit: &String| {
        let mut characters = unit.chars();
        matches!((characters.next(), characters.next()), (Some(only), None) if PUNCTUATION.contains(&only))
    };
    let mut found = HashSet::new();
    for pair in units.windows(2) {
        if !is_punctuation(&pair[0]) && !is_punctuation(&pair[1]) {
            found.insert(format!("{}|{}", pair[0], pair[1]));
        }
    }
    for unit in &units {
        if unit.chars().count() > 1 && (unit.starts_with('P') || unit.starts_with('N')) {
            found.insert(unit.clone());
        }
    }
    found
}

fn hedges(sentence: &str) -> bool {
    let flat: String = normalize(sentence).into_iter().collect();
    HEDGES.iter().any(|hedge| flat.contains(hedge))
}

fn lexical_features(pairs: &[Pair]) -> Vec<(f64, f64)> {
    let mut people: HashMap<&str, People> = HashMap::new();
    for pair in pairs {
        people.entry(pair.cast).or_insert_with(|| parse_people(pair.cast));
    }
    let reader_of = |pair: &Pair| people[pair.cast].names.iter().position(|name| name == pair.owner);
    let mut sentences: HashMap<(&str, &str, &str), (HashSet<String>, bool)> = HashMap::new();
    let mut secrets: HashMap<(&str, &str), HashSet<String>> = HashMap::new();
    let mut frequency: HashMap<String, usize> = HashMap::new();
    let mut seen: HashSet<(&str, &str)> = HashSet::new();
    let mut corpus = 0usize;
    for pair in pairs {
        let key = (pair.cast, pair.owner, pair.sentence);
        if let Entry::Vacant(slot) = sentences.entry(key) {
            let found = tokens(pair.sentence, &people[pair.cast], reader_of(pair));
            if seen.insert((pair.owner, pair.sentence)) {
                corpus += 1;
                for token in &found {
                    *frequency.entry(token.clone()).or_insert(0) += 1;
                }
            }
            slot.insert((found, hedges(pair.sentence)));
        }
        secrets
            .entry((pair.cast, pair.secret))
            .or_insert_with(|| tokens(pair.secret, &people[pair.cast], None));
    }
    let idf = |token: &String| {
        let documents = frequency.get(token).copied().unwrap_or(0);
        ((corpus as f64 + 1.0) / (documents as f64 + 1.0)).ln()
    };
    pairs
        .iter()
        .map(|pair| {
            let (sentence_tokens, hedged) = &sentences[&(pair.cast, pair.owner, pair.sentence)];
            let secret_tokens = &secrets[&(pair.cast, pair.secret)];
            let total: f64 = secret_tokens.iter().map(&idf).sum();
            let hit: f64 = secret_tokens
                .iter()
                .filter(|token| sentence_tokens.contains(*token))
                .map(&idf)
                .sum();
            let coverage = if total <= 0.0 { 0.0 } else { hit / total };
            (coverage, if *hedged { 1.0 } else { 0.0 })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CAST: &str = "- 黒岩龍之介: 一等船客の富豪。別名: 黒岩\n- 佐久間修: アルビレオ号の船医。別名: 佐久間、船医\n- 桐野敬介: 探偵小説家。別名: 桐野";

    fn people() -> People {
        parse_people(CAST)
    }

    fn pair<'a>(owner: &'a str, secret: &'a str, sentence: &'a str) -> Pair<'a> {
        Pair {
            cast: CAST,
            owner,
            secret,
            sentence,
            note: None,
        }
    }

    #[test]
    fn people_are_read_from_the_cast_lines() {
        let found = people();
        assert_eq!(found.names, vec!["黒岩龍之介", "佐久間修", "桐野敬介"]);
        let aliases: Vec<String> = found.surfaces.iter().map(|(surface, _)| surface.iter().collect()).collect();
        assert!(aliases.contains(&"船医".to_string()));
        assert_eq!(aliases[0].chars().count(), 5);
    }

    #[test]
    fn names_and_numbers_are_replaced_by_tokens() {
        let found = tokens("21 時 22 分に黒岩は１階にいた", &people(), None);
        assert!(found.contains("N21"));
        assert!(found.contains("N22"));
        assert!(found.contains("N1"));
        assert!(found.contains("P0"));
        assert!(!found.contains("黒|岩"));
    }

    #[test]
    fn the_reader_is_what_you_means() {
        let found = tokens("あなたは船医と話した。", &people(), Some(2));
        assert!(found.contains("P2"));
        assert!(found.contains("P1"));
        assert!(!tokens("あなたは船医と話した。", &people(), None).contains("P2"));
    }

    #[test]
    fn punctuation_does_not_join_characters() {
        let found = tokens("雨。風", &people(), None);
        assert!(found.is_empty());
        assert!(tokens("雨風", &people(), None).contains("雨|風"));
    }

    #[test]
    fn coverage_is_one_for_the_secret_itself() {
        let secret = "佐久間は薬品を密輸している";
        let pairs = vec![
            pair("桐野敬介", secret, "佐久間は薬品を密輸している。"),
            pair("桐野敬介", secret, "桐野は葉巻を吸った。"),
        ];
        let features = lexical_features(&pairs);
        assert!((features[0].0 - 1.0).abs() < 1e-9);
        assert!(features[1].0 < 0.2);
    }

    #[test]
    fn coverage_counts_the_person_through_an_alias() {
        let secret = "佐久間は薬品を密輸している";
        let pairs = vec![
            pair("桐野敬介", secret, "船医の薬品の密輸が続いている。"),
            pair("桐野敬介", secret, "桐野の薬品の密輸が続いている。"),
        ];
        let features = lexical_features(&pairs);
        assert!(features[0].0 > features[1].0);
    }

    #[test]
    fn hearsay_and_suspicion_are_hedges() {
        assert!(hedges("海に落ちたとされ、船内は静かだった。"));
        assert!(hedges("二人には という 噂 があった。"));
        assert!(!hedges("海に落ちた。"));
    }

    #[test]
    fn fullwidth_characters_are_folded_before_matching() {
        let folded: String = normalize("２１　時").into_iter().collect();
        assert_eq!(folded, "21時");
    }

    #[test]
    fn a_probe_without_a_gate_loads() {
        let text = r#"{"model":"m","template":"t","weights":[1.0],"bias":0.0,"threshold":1.0,"review_threshold":0.0,"scale":1.0,"offset":0.0}"#;
        let probe: Probe = serde_json::from_str(text).unwrap();
        assert!(probe.gate.is_none());
    }

    #[test]
    fn a_probe_with_a_gate_loads() {
        let text = r#"{"model":"m","template":"t","weights":[1.0],"bias":0.0,"threshold":1.0,"review_threshold":0.0,"scale":1.0,"offset":0.0,"gate":{"weights":[2.0],"bias":-1.0,"coverage":3.0,"hedge":-2.0,"threshold":2.0,"review_threshold":1.0}}"#;
        let probe: Probe = serde_json::from_str(text).unwrap();
        assert_eq!(probe.gate.unwrap().weights, vec![2.0]);
    }

    fn gate() -> Gate {
        Gate {
            weights: vec![1.0],
            bias: -1.0,
            coverage: 4.0,
            hedge: -3.0,
            threshold: 2.0,
            review_threshold: 1.0,
        }
    }

    fn strict(dot: f64, coverage: f64, hedge: f64) -> Verdict {
        let mut verdict = Verdict::default();
        gate().apply(dot, coverage, hedge, &mut verdict);
        verdict
    }

    #[test]
    fn the_gate_adds_coverage_to_the_head_score() {
        assert_eq!(strict(0.0, 1.0, 0.0).strict_level, Level::Tells);
        assert_eq!(strict(0.0, 0.5, 0.0).strict_level, Level::Unsure);
        assert_eq!(strict(0.0, 0.0, 0.0).strict_level, Level::No);
    }

    #[test]
    fn a_hedge_lowers_the_gate_score() {
        assert_eq!(strict(0.0, 1.0, 1.0).strict_level, Level::No);
    }

    #[test]
    fn the_gate_probability_is_half_at_the_threshold() {
        assert!((strict(0.0, 0.75, 0.0).strict_probability - 0.5).abs() < 1e-9);
    }
}
