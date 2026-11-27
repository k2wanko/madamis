use crate::explore;
use crate::play::{Model, Rule, Search};
use crate::scenario::Phase;
use std::error::Error;
use std::time::Instant;

const STATE_LIMIT: usize = 5_000_000;
const PHASES: [Phase; 5] = [
    Phase::Investigate(2),
    Phase::Discuss,
    Phase::Investigate(2),
    Phase::Discuss,
    Phase::Vote,
];

fn empty(cards: usize) -> Model {
    let players = (cards.div_ceil(4)).max(3);
    Model {
        players: (0..players).map(|player| format!("p{player}")).collect(),
        culprit: 0,
        facts: vec!["goal".to_string()],
        card_names: (0..cards).map(|card| format!("c{card}")).collect(),
        card_lines: vec![0; cards],
        gives: vec![Vec::new(); cards],
        known: vec![Vec::new(); players],
        rules: Vec::new(),
        goal: 0,
        phases: PHASES.to_vec(),
        hide: true,
        ..Default::default()
    }
}

fn fact(model: &mut Model, name: String) -> usize {
    model.facts.push(name);
    model.facts.len() - 1
}

fn rule(model: &mut Model, premises: Vec<usize>, conclusion: usize) {
    model.rules.push(Rule {
        line: 0,
        text: String::new(),
        premises,
        conclusion,
        defeaters: Vec::new(),
    });
}

fn flat(premises: usize, alternatives: usize) -> Model {
    let mut model = empty(premises * alternatives);
    let mut needed = Vec::new();
    for premise in 0..premises {
        let id = fact(&mut model, format!("f{premise}"));
        for alternative in 0..alternatives {
            model.gives[premise * alternatives + alternative].push(id);
        }
        needed.push(id);
    }
    rule(&mut model, needed, 0);
    model
}

fn layered(premises: usize, alternatives: usize) -> Model {
    let mut model = empty(premises * 4 * alternatives);
    let mut needed = Vec::new();
    let mut card = 0;
    for premise in 0..premises {
        let middle = fact(&mut model, format!("m{premise}"));
        for route in 0..2 {
            let mut pair = Vec::new();
            for part in 0..2 {
                let leaf = fact(&mut model, format!("l{premise}-{route}-{part}"));
                for _ in 0..alternatives {
                    model.gives[card].push(leaf);
                    card += 1;
                }
                pair.push(leaf);
            }
            rule(&mut model, pair, middle);
        }
        needed.push(middle);
    }
    rule(&mut model, needed, 0);
    model
}

fn verdict(search: &Search) -> String {
    match search {
        Search::Proved(derivations) => format!("証明(導出 {} 本)", derivations.len()),
        Search::Refuted(removed) => format!("反例({} 枚)", removed.len()),
        Search::Limit => "打ち切り".to_string(),
    }
}

fn measure(shape: &str, premises: usize, alternatives: usize, model: &Model) {
    let goal = [model.goal];
    let started = Instant::now();
    let cuts = model.prove(&[], model.budget(), &goal, &[]);
    let cut_seconds = started.elapsed().as_secs_f64();
    let started = Instant::now();
    let simple = model.search(&[], model.budget(), &goal, &[]);
    let simple_seconds = started.elapsed().as_secs_f64();
    println!(
        "| {shape} | {premises} | {alternatives} | {} | {} | {} | {cut_seconds:.4} | {} | {simple_seconds:.4} |",
        model.gives.len(),
        model.players.len(),
        verdict(&cuts),
        verdict(&simple),
    );
}

pub fn run() -> Result<(), Box<dyn Error>> {
    println!("## 全状態の列挙(3 人、調査 2 トークン × 2 回、犯人だけが隠す)\n");
    println!("| カード | 状態の数 | 投票時点の状態 | 秒 |\n|---|---|---|---|");
    for cards in [2, 4, 6, 8, 10, 12, 14, 16] {
        let started = Instant::now();
        let explored = explore::explore(cards, 3, &PHASES, true, STATE_LIMIT);
        let seconds = started.elapsed().as_secs_f64();
        match explored {
            Some(explored) => println!("| {cards} | {} | {} | {seconds:.3} |", explored.states, explored.finals.len()),
            None => println!("| {cards} | {STATE_LIMIT} を超えて打ち切り | - | {seconds:.3} |"),
        }
    }
    println!("\n## 証明の速さ(カードだけで解けるか。犯人は 4 枚まで隠せる)\n");
    println!("| 形 | 根拠の数 | 代わりのカード | カード | 人数 | 切断集合 | 秒 | 単純な探索 | 秒 |\n|---|---|---|---|---|---|---|---|---|");
    for premises in [4, 25, 100, 400] {
        for alternatives in [4, 5] {
            measure("並列", premises, alternatives, &flat(premises, alternatives));
        }
    }
    for premises in [4, 25, 100] {
        for alternatives in [2, 3] {
            measure("2 段", premises, alternatives, &layered(premises, alternatives));
        }
    }
    Ok(())
}
