use crate::check::{Diagnostic, Related, Severity};
use crate::play::Model;
use crate::scenario::{
    ACTIONS_FILE, ActionTarget, Actors, CARDS_FILE, DEDUCTIONS_FILE, Game, PERSONS_FILE, RULES_FILE, SECRETS_FILE,
    Success,
};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Person(usize),
    Role { holder: usize, fact: usize },
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub line: usize,
    pub name: String,
    pub actors: Vec<usize>,
    pub target: Target,
    pub success: Success,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub low: u32,
    pub high: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Possible {
    pub success: bool,
    pub failure: bool,
}

#[derive(Default)]
pub struct Report {
    pub diagnostics: Vec<Diagnostic>,
    pub proved: Vec<String>,
    pub claims: Vec<Value>,
}

impl Spec {
    pub fn subject(&self) -> usize {
        match self.target {
            Target::Person(person) => person,
            Target::Role { holder, .. } => holder,
        }
    }

    pub fn contenders(&self) -> Vec<usize> {
        let subject = self.subject();
        self.actors.iter().copied().filter(|actor| *actor != subject).collect()
    }

    pub fn role_fact(&self) -> Option<usize> {
        match (&self.target, self.success) {
            (Target::Role { fact, .. }, Success::Outpower | Success::RightChoice) => Some(*fact),
            _ => None,
        }
    }

    pub fn certificate(&self, model: &Model) -> Value {
        let target = match &self.target {
            Target::Person(person) => json!({"person": model.players[*person]}),
            Target::Role { holder, fact } => json!({"role": model.facts[*fact], "holder": model.players[*holder]}),
        };
        let success = match self.success {
            Success::Outpower => json!({"kind": "outpower"}),
            Success::PowerAtLeast(value) => json!({"kind": "at-least", "value": value}),
            Success::RightChoice => json!({"kind": "choice"}),
        };
        json!({
            "name": self.name,
            "actors": self.actors.iter().map(|actor| &model.players[*actor]).collect::<Vec<_>>(),
            "target": target,
            "success": success,
        })
    }
}

fn base_power(model: &Model, player: usize) -> u32 {
    model.power.get(player).copied().unwrap_or(0)
}

fn card_power(model: &Model, card: usize) -> u32 {
    model.card_power.get(card).copied().unwrap_or(0)
}

fn gain(model: &Model, player: usize) -> u32 {
    let players = model.players.len();
    let mut candidates: Vec<(u32, usize)> = (0..model.gives.len())
        .filter(|card| card_power(model, *card) > 0 && model.live(*card))
        .filter(|card| match model.give {
            true => (0..players).any(|other| model.can_draw(other, *card)),
            false => model.can_draw(player, *card),
        })
        .map(|card| (card_power(model, card), model.first_round(card)))
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0));
    let rounds = model.rounds();
    let share = match model.give {
        true => players,
        false => 1,
    };
    let slots_from = |round: usize| rounds.iter().skip(round - 1).sum::<usize>() * share;
    let mut chosen: Vec<usize> = Vec::new();
    let mut total = 0;
    for (power, first) in candidates {
        chosen.push(first);
        let top = chosen.iter().copied().max().unwrap_or(0);
        let fits = (1..=top).all(|round| chosen.iter().filter(|other| **other >= round).count() <= slots_from(round));
        match fits {
            true => total += power,
            false => {
                chosen.pop();
            }
        }
    }
    total
}

pub fn ranges(model: &Model) -> Vec<Range> {
    (0..model.players.len())
        .map(|player| {
            let low = base_power(model, player);
            Range {
                low,
                high: low + gain(model, player),
            }
        })
        .collect()
}

pub fn possible(spec: &Spec, ranges: &[Range]) -> Possible {
    let subject = ranges[spec.subject()];
    let actors: Vec<Range> = spec.contenders().iter().map(|actor| ranges[*actor]).collect();
    match spec.success {
        Success::Outpower => Possible {
            success: actors.iter().any(|actor| actor.high > subject.low),
            failure: actors.iter().any(|actor| actor.low <= subject.high),
        },
        Success::PowerAtLeast(need) => Possible {
            success: actors.iter().any(|actor| actor.high >= need),
            failure: actors.iter().any(|actor| actor.low < need),
        },
        Success::RightChoice => Possible {
            success: true,
            failure: true,
        },
    }
}

pub fn outcome_of(model: &Model, name: &str) -> Option<(Possible, String)> {
    let spec = model.actions.iter().find(|spec| spec.name == name)?;
    let ranges = ranges(model);
    Some((possible(spec, &ranges), ranges_text(model, &ranges)))
}

pub fn ranges_text(model: &Model, ranges: &[Range]) -> String {
    model
        .players
        .iter()
        .zip(ranges)
        .map(|(player, range)| match range.low == range.high {
            true => format!("{player} {}", range.low),
            false => format!("{player} {}〜{}", range.low, range.high),
        })
        .collect::<Vec<_>>()
        .join("、")
}

pub fn resolve(
    game: &Game,
    players: &[String],
    culprit: usize,
    facts: &[String],
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Spec> {
    let position = |name: &str| players.iter().position(|player| player == name);
    let mut specs = Vec::new();
    for action in &game.actions {
        let mut report = |code: &'static str, mark: &str, message: String, help: Vec<String>| {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code,
                file: ACTIONS_FILE.to_string(),
                line: action.line,
                message,
                mark: mark.to_string(),
                help,
                ..Default::default()
            })
        };
        let mut actors = Vec::new();
        let mut valid = true;
        for who in &action.actors {
            match who {
                Actors::Culprit => actors.push(culprit),
                Actors::Everyone => actors.extend(0..players.len()),
                Actors::Named(name) => match position(name) {
                    Some(player) => actors.push(player),
                    None => {
                        valid = false;
                        report(
                            "table-row",
                            name,
                            format!("できる人「{name}」は、{PERSONS_FILE} で役割が「プレイヤー」の人物ではない"),
                            Vec::new(),
                        );
                    }
                },
            }
        }
        let target = match &action.target {
            ActionTarget::Person(name) => position(name).map(Target::Person).or_else(|| {
                report(
                    "action-target-unknown",
                    &action.target_text,
                    format!("対象「{name}」は、役割が「プレイヤー」の人物ではない"),
                    vec!["プレイヤーの人物か、プレイヤーが持つ役を書く".to_string()],
                );
                None
            }),
            ActionTarget::Role { role, holder, fact } => {
                match (position(holder), facts.iter().position(|text| text == fact)) {
                    (Some(holder), Some(fact)) => Some(Target::Role { holder, fact }),
                    _ => {
                        report(
                            "action-target-unknown",
                            &action.target_text,
                            format!("役「{role}」の人物「{holder}」は、役割が「プレイヤー」の人物ではない"),
                            vec![format!("{SECRETS_FILE} の「{role}は…である」に、プレイヤーを書く")],
                        );
                        None
                    }
                }
            }
        };
        let (Some(target), true) = (target, valid) else {
            continue;
        };
        actors.sort_unstable();
        actors.dedup();
        let spec = Spec {
            line: action.line,
            name: action.name.clone(),
            actors,
            target,
            success: action.success,
        };
        if spec.contenders().is_empty() {
            report(
                "table-row",
                &action.target_text,
                format!("アクション「{}」のできる人が、対象の本人しかいない", action.name),
                vec!["対象以外の人物も、できる人に加える".to_string()],
            );
            continue;
        }
        specs.push(spec);
    }
    specs
}

fn conflict(game: &Game, diagnostics: &mut Vec<Diagnostic>) {
    match (game.has_actions_file, game.rules.action_phase) {
        (true, false) => diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "rules-conflict",
            file: RULES_FILE.to_string(),
            line: game.rules.phases_line,
            message: format!("{ACTIONS_FILE} があるが、進行に「アクション」がない"),
            mark: "投票".to_string(),
            help: vec![
                "進行の最後を「… → 投票 → アクション」にするか、アクションを使わないなら アクション.md を消す"
                    .to_string(),
            ],
            ..Default::default()
        }),
        (false, true) => diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "rules-conflict",
            file: RULES_FILE.to_string(),
            line: game.rules.phases_line,
            message: format!("進行に「アクション」があるが、{ACTIONS_FILE} がない"),
            mark: "アクション".to_string(),
            help: vec![format!(
                "{ACTIONS_FILE} に「名前 | できる人 | 対象 | 成功の条件」の表を書くか、進行から「アクション」を外す"
            )],
            ..Default::default()
        }),
        _ => {}
    }
}

fn extreme(model: &Model, spec: &Spec, pick: impl Fn(&Range) -> u32, largest: bool, ranges: &[Range]) -> (u32, String) {
    let values: Vec<(u32, usize)> = spec
        .contenders()
        .into_iter()
        .map(|actor| (pick(&ranges[actor]), actor))
        .collect();
    let value = match largest {
        true => values.iter().map(|item| item.0).max(),
        false => values.iter().map(|item| item.0).min(),
    }
    .unwrap_or(0);
    let who: Vec<&str> = values
        .iter()
        .filter(|item| item.0 == value)
        .map(|item| model.players[item.1].as_str())
        .collect();
    (value, who.join("、"))
}

fn decided_notes(model: &Model, spec: &Spec, ranges: &[Range], outcome: Possible) -> Vec<String> {
    let subject = &model.players[spec.subject()];
    let target = ranges[spec.subject()];
    let (high, strongest) = extreme(model, spec, |range| range.high, true, ranges);
    let (low, weakest) = extreme(model, spec, |range| range.low, false, ranges);
    let line = match (spec.success, outcome.success) {
        (Success::Outpower, false) => format!(
            "できる人のパワーは多くても {high}({strongest})。対象 {subject} のパワーは少なくても {}。{high} では、{} を上回れない",
            target.low, target.low
        ),
        (Success::Outpower, true) => format!(
            "できる人のパワーは少なくても {low}({weakest})。対象 {subject} のパワーは多くても {}。{low} あれば、必ず上回る",
            target.high
        ),
        (Success::PowerAtLeast(need), false) => {
            format!("できる人のパワーは多くても {high}({strongest})。成功に要る {need} に届かない")
        }
        (Success::PowerAtLeast(need), true) => {
            format!("できる人のパワーは少なくても {low}({weakest})。成功に要る {need} を必ず満たす")
        }
        (Success::RightChoice, _) => String::new(),
    };
    vec![line, format!("パワーの範囲: {}", ranges_text(model, ranges))]
}

pub fn check(game: &Game, model: &Model) -> Report {
    let mut report = Report::default();
    conflict(game, &mut report.diagnostics);
    if model.actions.is_empty() {
        return report;
    }
    let ranges = ranges(model);
    report.claims.push(json!({
        "claim": "power",
        "name": "パワーの範囲",
        "ranges": model.players.iter().zip(&ranges).map(|(player, range)| json!({
            "player": player,
            "low": range.low,
            "high": range.high,
        })).collect::<Vec<_>>(),
    }));
    let all_visible = vec![true; model.gives.len()];
    let mut open = 0;
    let mut guessed = 0;
    for spec in &model.actions {
        let Some(declared) = game.actions.iter().find(|action| action.line == spec.line) else {
            continue;
        };
        let outcome = possible(spec, &ranges);
        let mut claim = json!({
            "claim": "action",
            "name": format!("アクション「{}」", spec.name),
            "action": spec.name,
            "success": outcome.success,
            "failure": outcome.failure,
        });
        if let Some(fact) = spec.role_fact() {
            let contenders = spec.contenders();
            let role = &model.facts[fact];
            let why = model.derive(&all_visible, &contenders);
            if why[fact].is_none() {
                report.diagnostics.push(Diagnostic {
                    severity: Severity::Error,
                    code: "action-target-unreachable",
                    file: ACTIONS_FILE.to_string(),
                    line: spec.line,
                    message: format!(
                        "アクション「{}」の対象「{}」は、できる人の知識と、すべてのカードが公開されたときの推理からも、誰かわからない",
                        spec.name, declared.target_text
                    ),
                    mark: declared.target_text.clone(),
                    notes: vec![format!("わからない事実: 「{role}」")],
                    help: vec![format!(
                        "{CARDS_FILE} の「示すこと」か、{DEDUCTIONS_FILE} の推理で、「{role}」に届くようにする"
                    )],
                    ..Default::default()
                });
                continue;
            }
            claim["group"] = json!(contenders.iter().map(|actor| &model.players[*actor]).collect::<Vec<_>>());
            claim["role"] = json!(role);
            claim["derivation"] = model.steps_json(&model.steps(&why, fact));
            guessed += 1;
            if contenders.iter().all(|actor| model.known[*actor].contains(&fact)) {
                report.diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: "action-target-known",
                    file: ACTIONS_FILE.to_string(),
                    line: spec.line,
                    message: format!(
                        "アクション「{}」の対象「{}」は、できる人の全員が最初から知っている。「選ぶ」ことが意味を持たない",
                        spec.name, declared.target_text
                    ),
                    mark: declared.target_text.clone(),
                    notes: vec![format!("できる人: {}", contenders.iter().map(|actor| model.players[*actor].as_str()).collect::<Vec<_>>().join("、"))],
                    help: vec![format!(
                        "{SECRETS_FILE} の「知っている人」を減らすか、アクションのできる人を絞る"
                    )],
                    ..Default::default()
                });
            }
        }
        report.claims.push(claim);
        if outcome.success && outcome.failure {
            open += 1;
            continue;
        }
        let word = match outcome.success {
            true => "失敗しない",
            false => "成功しない",
        };
        report.diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "action-decided",
            file: ACTIONS_FILE.to_string(),
            line: spec.line,
            message: format!("アクション「{}」は、どの進行でも{word}。パワーだけで結果が決まっている", spec.name),
            mark: declared.success_text.clone(),
            notes: decided_notes(model, spec, &ranges, outcome),
            related: vec![Related {
                file: RULES_FILE.to_string(),
                line: game.rules.phases_line,
                mark: "アクション".to_string(),
                label: "投票のあとに行う".to_string(),
            }],
            help: vec![format!(
                "{PERSONS_FILE} の「パワー」、{CARDS_FILE} の「パワー」、{ACTIONS_FILE} の「成功の条件」のどれかを直して、成功も失敗もありうるようにする"
            )],
            ..Default::default()
        });
    }
    if open > 0 {
        let role = match guessed {
            0 => String::new(),
            count => format!("。対象の役を当てる {count} 件は、すべてのカードが公開されれば推理で届く"),
        };
        report.proved.push(format!(
            "アクション {open} 件は、成功する進行も失敗する進行もある(パワーの範囲: {}){role}",
            ranges_text(model, &ranges)
        ));
    }
    report
}
