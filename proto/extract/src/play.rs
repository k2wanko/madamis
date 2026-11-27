use crate::action;
use crate::check::{Diagnostic, Related, Severity};
use crate::scenario::{
    CARDS_FILE, Conclusion, Condition, DEDUCTIONS_FILE, Disclosure, Drawers, GOALS_FILE, Game, Gate,
    PERSONS_FILE, PLAYER_ROLE, Person, Phase, RULES_FILE, SECRETS_FILE, culprit_fact,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};

pub const NODE_LIMIT: usize = 400_000;
const SUGGESTION_THRESHOLD: f64 = 0.5;
const NOTE_LIMIT: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Card(usize),
    Known(usize),
    Rule(usize),
}

#[derive(Clone)]
pub struct Rule {
    pub line: usize,
    pub text: String,
    pub premises: Vec<usize>,
    pub conclusion: usize,
    pub defeaters: Vec<usize>,
}

#[derive(Clone, Default)]
pub struct Traits {
    pub prereq: Option<usize>,
    pub gate: usize,
    pub only: Option<Vec<usize>>,
    pub must_open: bool,
    pub sealed: bool,
    pub locked: bool,
    pub gone: bool,
    pub loose: bool,
}

static PLAIN: Traits = Traits {
    prereq: None,
    gate: 0,
    only: None,
    must_open: false,
    sealed: false,
    locked: false,
    gone: false,
    loose: false,
};

#[derive(Clone, Default)]
pub struct Model {
    pub players: Vec<String>,
    pub culprit: usize,
    pub facts: Vec<String>,
    pub card_names: Vec<String>,
    pub card_lines: Vec<usize>,
    pub gives: Vec<Vec<usize>>,
    pub known: Vec<Vec<usize>>,
    pub rules: Vec<Rule>,
    pub goal: usize,
    pub phases: Vec<Phase>,
    pub hide: bool,
    pub side: Vec<bool>,
    pub traits: Vec<Traits>,
    pub protect: Vec<(usize, usize)>,
    pub withheld: Vec<(usize, usize)>,
    pub stranded: Vec<usize>,
    pub exclusive: Vec<usize>,
    pub deferred: Vec<usize>,
    pub sealed_shown: bool,
    pub everyone_lies: bool,
    pub notes: Vec<String>,
    pub power: Vec<u32>,
    pub card_power: Vec<u32>,
    pub give: bool,
    pub actions: Vec<action::Spec>,
}

pub enum Search {
    Proved(Vec<Vec<(usize, Why)>>),
    Refuted(Vec<usize>),
    Limit,
}

pub struct Outcome {
    pub diagnostics: Vec<Diagnostic>,
    pub proved: Vec<String>,
    pub certificate: Option<Value>,
}

#[derive(Default)]
struct Interner {
    facts: Vec<String>,
    index: HashMap<String, usize>,
}

impl Interner {
    fn intern(&mut self, name: &str) -> usize {
        if let Some(fact) = self.index.get(name) {
            return *fact;
        }
        self.facts.push(name.to_string());
        self.index.insert(name.to_string(), self.facts.len() - 1);
        self.facts.len() - 1
    }
}

fn bigrams(text: &str) -> HashSet<(char, char)> {
    let chars: Vec<char> = text.chars().collect();
    chars.windows(2).map(|pair| (pair[0], pair[1])).collect()
}

fn closest<'a>(name: &str, candidates: &'a [String]) -> Option<&'a str> {
    let wanted = bigrams(name);
    candidates
        .iter()
        .map(|candidate| {
            let other = bigrams(candidate);
            let shared = wanted.intersection(&other).count() as f64;
            (shared / wanted.len().max(other.len()).max(1) as f64, candidate)
        })
        .filter(|(score, _)| *score >= SUGGESTION_THRESHOLD)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, candidate)| candidate.as_str())
}

fn quoted(names: &[String]) -> String {
    names.iter().map(|name| format!("「{name}」")).collect::<Vec<_>>().join("")
}

impl Model {
    pub fn tokens_per_player(&self) -> usize {
        self.phases
            .iter()
            .map(|phase| match phase {
                Phase::Investigate(tokens) => *tokens as usize,
                _ => 0,
            })
            .sum()
    }

    pub fn first_tokens(&self) -> usize {
        self.phases
            .iter()
            .find_map(|phase| match phase {
                Phase::Investigate(tokens) => Some(*tokens as usize),
                _ => None,
            })
            .unwrap_or(0)
    }

    pub fn traits(&self, card: usize) -> &Traits {
        self.traits.get(card).unwrap_or(&PLAIN)
    }

    pub fn on_side(&self, player: usize) -> bool {
        player == self.culprit || self.side.get(player).copied().unwrap_or(false)
    }

    pub fn side_members(&self) -> Vec<usize> {
        (0..self.players.len()).filter(|player| self.on_side(*player)).collect()
    }

    pub fn can_draw(&self, player: usize, card: usize) -> bool {
        self.traits(card).only.as_ref().is_none_or(|only| only.contains(&player))
    }

    pub fn rounds(&self) -> Vec<usize> {
        self.phases
            .iter()
            .filter_map(|phase| match phase {
                Phase::Investigate(tokens) => Some(*tokens as usize),
                _ => None,
            })
            .collect()
    }

    pub fn chain(&self, card: usize) -> Vec<usize> {
        let mut chain = vec![card];
        let mut current = card;
        while let Some(next) = self.traits(current).prereq {
            if chain.contains(&next) {
                break;
            }
            chain.push(next);
            current = next;
        }
        chain
    }

    pub fn first_round(&self, card: usize) -> usize {
        self.chain(card)
            .iter()
            .map(|link| self.traits(*link).gate)
            .max()
            .unwrap_or(0)
            .max(1)
    }

    pub fn can_hide(&self, card: usize) -> bool {
        let traits = self.traits(card);
        !traits.locked && !traits.gone && (self.hide || traits.sealed)
    }

    pub fn live(&self, card: usize) -> bool {
        self.traits.is_empty() || !self.chain(card).iter().any(|link| self.traits(*link).gone)
    }

    pub fn free(&self, card: usize) -> bool {
        !self.live(card) || self.traits(card).loose
    }

    fn cost(&self, cut: &[usize]) -> usize {
        cut.iter().filter(|card| !self.free(**card)).count()
    }

    fn plain(&self) -> bool {
        self.traits
            .iter()
            .all(|traits| traits.prereq.is_none() && traits.gate <= 1 && traits.only.is_none())
    }

    fn steady(&self, card: usize) -> bool {
        self.live(card) && !self.traits(card).loose && self.traits(card).only.is_none()
    }

    fn deferrable(&self, card: usize) -> bool {
        self.chain(card)
            .iter()
            .skip(1)
            .any(|link| self.can_hide(*link) || self.traits(*link).only.is_some())
    }

    fn removable(&self, card: usize, remaining: usize) -> bool {
        self.can_hide(card) || remaining > 0
    }

    fn allowed(&self, cut: &[usize], budget: usize, remaining: usize) -> bool {
        self.cost(cut) <= budget
            && cut.iter().filter(|card| !self.free(**card) && !self.can_hide(**card)).count() <= remaining
    }

    fn effective(&self, visible: &[bool]) -> Vec<bool> {
        if self.traits.is_empty() {
            return visible.to_vec();
        }
        (0..visible.len())
            .map(|card| {
                self.chain(card)
                    .iter()
                    .all(|link| visible[*link] && !self.traits(*link).gone)
            })
            .collect()
    }

    fn arrivals(&self, round: usize) -> usize {
        (0..self.gives.len())
            .filter(|card| self.steady(*card) && self.first_round(*card) == round)
            .count()
    }

    pub fn remaining(&self) -> usize {
        let rounds = self.rounds();
        if rounds.is_empty() {
            return self.gives.len();
        }
        let late = (0..self.gives.len())
            .filter(|card| self.live(*card) && !self.steady(*card))
            .count();
        let mut pool = 0;
        for (index, tokens) in rounds.iter().enumerate() {
            pool += self.arrivals(index + 1);
            if index + 1 == rounds.len() {
                pool += late;
            }
            pool -= (tokens * self.players.len()).min(pool);
        }
        pool
    }

    fn drawn_before_last(&self) -> usize {
        let rounds = self.rounds();
        let mut pool = 0;
        let mut drawn = 0;
        for (index, tokens) in rounds.iter().enumerate().take(rounds.len().saturating_sub(1)) {
            pool += self.arrivals(index + 1);
            let draws = (tokens * self.players.len()).min(pool);
            drawn += draws;
            pool -= draws;
        }
        drawn
    }

    pub fn least_left(&self) -> usize {
        let tokens = self.rounds().iter().sum::<usize>() * self.players.len();
        self.gives.len().saturating_sub(tokens)
    }

    pub fn hidden_limit(&self) -> usize {
        let hideable = (0..self.gives.len()).filter(|card| self.can_hide(*card)).count();
        let members = self.side_members().len();
        if !self.plain() {
            return (self.rounds().iter().sum::<usize>() * members).min(hideable);
        }
        let mut left = self.gives.len();
        let mut hidden = 0;
        for tokens in self.rounds() {
            hidden += (tokens * members).min(left);
            left -= (tokens * self.players.len()).min(left);
        }
        hidden.min(hideable)
    }

    pub fn budget(&self) -> usize {
        self.hidden_limit() + self.remaining()
    }

    pub fn others(&self) -> Vec<usize> {
        (0..self.players.len()).filter(|player| !self.on_side(*player)).collect()
    }

    pub fn derive(&self, visible: &[bool], group: &[usize]) -> Vec<Option<Why>> {
        let mut why: Vec<Option<Why>> = vec![None; self.facts.len()];
        for player in group {
            for fact in &self.known[*player] {
                why[*fact].get_or_insert(Why::Known(*player));
            }
        }
        let shown = self.effective(visible);
        for (card, facts) in self.gives.iter().enumerate().filter(|(card, _)| shown[*card]) {
            for fact in facts {
                why[*fact].get_or_insert(Why::Card(card));
            }
        }
        loop {
            let mut changed = false;
            for (index, rule) in self.rules.iter().enumerate() {
                if rule.defeaters.is_empty()
                    && why[rule.conclusion].is_none()
                    && rule.premises.iter().all(|premise| why[*premise].is_some())
                {
                    why[rule.conclusion] = Some(Why::Rule(index));
                    changed = true;
                }
            }
            if !changed {
                return why;
            }
        }
    }

    fn mask(&self, removed: &[usize]) -> Vec<bool> {
        let mut visible = vec![true; self.gives.len()];
        for card in removed {
            visible[*card] = false;
        }
        visible
    }

    pub fn steps(&self, why: &[Option<Why>], fact: usize) -> Vec<(usize, Why)> {
        let mut steps = Vec::new();
        let mut done = HashSet::new();
        self.collect_steps(why, fact, &mut done, &mut steps);
        steps
    }

    fn collect_steps(
        &self,
        why: &[Option<Why>],
        fact: usize,
        done: &mut HashSet<usize>,
        steps: &mut Vec<(usize, Why)>,
    ) {
        let Some(reason) = why[fact] else { return };
        if !done.insert(fact) {
            return;
        }
        if let Why::Rule(rule) = reason {
            for premise in &self.rules[rule].premises {
                self.collect_steps(why, *premise, done, steps);
            }
        }
        steps.push((fact, reason));
    }

    fn support(&self, steps: &[(usize, Why)]) -> Vec<usize> {
        let mut cards: Vec<usize> = steps
            .iter()
            .filter_map(|(_, why)| match why {
                Why::Card(card) => Some(*card),
                _ => None,
            })
            .flat_map(|card| self.chain(card))
            .collect();
        cards.sort_unstable();
        cards.dedup();
        cards
    }

    fn padded(&self, removed: &[usize], group: &[usize], keep: &[usize]) -> Option<Vec<usize>> {
        let missing = self.least_left().saturating_sub(removed.len());
        if missing == 0 {
            return Some(removed.to_vec());
        }
        let why = self.derive(&self.mask(removed), group);
        let needed: HashSet<usize> = keep
            .iter()
            .flat_map(|fact| self.support(&self.steps(&why, *fact)))
            .collect();
        let mut spare: Vec<usize> = (0..self.gives.len())
            .filter(|card| !removed.contains(card) && !needed.contains(card))
            .collect();
        spare.sort_by_key(|card| !self.free(*card));
        spare.truncate(missing);
        let mut all = removed.to_vec();
        all.extend(&spare);
        all.sort_unstable();
        let fits = spare.len() == missing && self.allowed(&all, self.budget(), self.remaining());
        match (fits, self.plain()) {
            (true, _) => Some(all),
            (false, true) => None,
            (false, false) => Some(removed.to_vec()),
        }
    }

    pub fn search(&self, group: &[usize], budget: usize, targets: &[usize], keep: &[usize]) -> Search {
        let remaining = self.remaining();
        let mut queue: VecDeque<Vec<usize>> = VecDeque::from([Vec::new()]);
        let mut visited: HashSet<Vec<usize>> = HashSet::from([Vec::new()]);
        let mut supports: HashSet<Vec<usize>> = HashSet::new();
        let mut derivations = Vec::new();
        while let Some(removed) = queue.pop_front() {
            let why = self.derive(&self.mask(&removed), group);
            if keep.iter().any(|fact| why[*fact].is_none()) {
                continue;
            }
            let Some(target) = targets.iter().find(|target| why[**target].is_some()) else {
                match self.padded(&removed, group, keep) {
                    Some(all) => return Search::Refuted(all),
                    None => continue,
                }
            };
            let steps = self.steps(&why, *target);
            let support = self.support(&steps);
            for card in &support {
                let mut child = removed.clone();
                child.push(*card);
                child.sort_unstable();
                if self.allowed(&child, budget, remaining) && visited.insert(child.clone()) {
                    queue.push_back(child);
                }
            }
            if supports.insert(support) {
                derivations.push(steps);
            }
            if visited.len() > NODE_LIMIT {
                return Search::Limit;
            }
        }
        Search::Proved(derivations)
    }

    fn packing(&self, group: &[usize], targets: &[usize], wanted: usize, remaining: usize) -> Vec<Vec<(usize, Why)>> {
        let mut visible: Vec<bool> = (0..self.gives.len()).map(|card| !self.traits(card).loose).collect();
        let mut derivations = Vec::new();
        while derivations.len() < wanted {
            let why = self.derive(&visible, group);
            let Some(target) = targets.iter().find(|target| why[**target].is_some()) else {
                break;
            };
            let steps = self.steps(&why, *target);
            let support: Vec<usize> = self
                .support(&steps)
                .into_iter()
                .filter(|card| self.removable(*card, remaining))
                .collect();
            if support.is_empty() {
                return vec![steps];
            }
            for card in support {
                visible[card] = false;
            }
            derivations.push(steps);
        }
        derivations
    }

    pub fn prove(&self, group: &[usize], budget: usize, targets: &[usize], keep: &[usize]) -> Search {
        let remaining = self.remaining();
        let mut cutter = Cutter::new(self, group, budget);
        let mut family: Vec<Vec<usize>> = vec![Vec::new()];
        for target in targets {
            let cuts = cutter.cuts(*target).0;
            family = product(self, &family, &cuts, budget);
            if family.is_empty() {
                break;
            }
        }
        if cutter.overflow {
            return Search::Limit;
        }
        family.sort_by_key(|cut| cut.len());
        for cut in family.iter().filter(|cut| self.allowed(cut, budget, remaining)) {
            let why = self.derive(&self.mask(cut), group);
            if keep.iter().all(|fact| why[*fact].is_some())
                && let Some(all) = self.padded(cut, group, keep)
            {
                return Search::Refuted(all);
            }
        }
        let packed = self.packing(group, targets, budget + 1, remaining);
        let enough = packed.len() > budget
            || packed
                .iter()
                .any(|steps| self.support(steps).iter().all(|card| !self.removable(*card, remaining)));
        match enough {
            true => Search::Proved(packed),
            false => match self.search(group, budget, targets, keep) {
                Search::Proved(derivations) => Search::Proved(derivations),
                _ => Search::Proved(packed),
            },
        }
    }

    pub fn cone(&self) -> HashSet<usize> {
        let mut cone = HashSet::from([self.goal]);
        let mut stack = vec![self.goal];
        while let Some(fact) = stack.pop() {
            for rule in self.rules.iter().filter(|rule| rule.defeaters.is_empty() && rule.conclusion == fact) {
                for premise in &rule.premises {
                    if cone.insert(*premise) {
                        stack.push(*premise);
                    }
                }
            }
        }
        cone
    }

    pub fn relevant_cards(&self) -> Vec<usize> {
        let cone = self.cone();
        let mut cards: Vec<usize> = (0..self.gives.len())
            .filter(|card| self.gives[*card].iter().any(|fact| cone.contains(fact)))
            .flat_map(|card| self.chain(card))
            .collect();
        cards.sort_unstable();
        cards.dedup();
        cards
    }

    pub fn first_cards(&self, player: usize, relevant: &[usize]) -> Vec<usize> {
        relevant
            .iter()
            .copied()
            .filter(|card| self.can_draw(player, *card) && self.first_round(*card) <= 1 && !self.traits(*card).gone)
            .collect()
    }

    pub fn early(&self, player: usize, relevant: &[usize], limit: usize) -> Result<Option<Vec<usize>>, usize> {
        let mut queue: VecDeque<Vec<usize>> = VecDeque::from([Vec::new()]);
        let mut tried = 0;
        while let Some(own) = queue.pop_front() {
            tried += 1;
            let mut visible = vec![false; self.gives.len()];
            for card in &own {
                visible[*card] = true;
            }
            if self.derive(&visible, &[player])[self.goal].is_some() {
                return Ok(Some(own));
            }
            if own.len() < limit {
                let after = own.last().map(|card| card + 1).unwrap_or(0);
                for card in relevant.iter().filter(|card| **card >= after) {
                    let mut next = own.clone();
                    next.push(*card);
                    queue.push_back(next);
                }
            }
            if tried > NODE_LIMIT {
                return Err(tried);
            }
        }
        Ok(None)
    }

    fn step_text(&self, step: &(usize, Why)) -> String {
        let fact = &self.facts[step.0];
        match step.1 {
            Why::Card(card) => format!("「{fact}」: カード「{}」が示す", self.card_names[card]),
            Why::Known(player) => format!("「{fact}」: {} が最初から知っている", self.players[player]),
            Why::Rule(rule) => format!(
                "「{fact}」: {} から導く({DEDUCTIONS_FILE}:{})",
                quoted(&self.rules[rule].premises.iter().map(|p| self.facts[*p].clone()).collect::<Vec<_>>()),
                self.rules[rule].line
            ),
        }
    }

    fn steps_text(&self, steps: &[(usize, Why)]) -> String {
        steps
            .iter()
            .enumerate()
            .map(|(index, step)| format!("{}. {}", index + 1, self.step_text(step)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn run_text(&self, removed: &[usize], outcome: &str) -> String {
        let remaining = self.remaining();
        let (loose, costly): (Vec<usize>, Vec<usize>) = removed.iter().copied().partition(|card| self.free(*card));
        let (fixed, free): (Vec<usize>, Vec<usize>) = costly.iter().copied().partition(|card| !self.can_hide(*card));
        let spill = remaining.saturating_sub(fixed.len()).min(free.len());
        let (hidden, extra) = free.split_at(free.len() - spill);
        let left: Vec<usize> = fixed.iter().chain(extra).copied().collect();
        let mut lines: Vec<String> = self.notes.iter().take(NOTE_LIMIT).cloned().collect();
        if self.notes.len() > NOTE_LIMIT {
            lines.push(format!("(同じような前提が、ほかに {} 件ある)", self.notes.len() - NOTE_LIMIT));
        }
        lines.extend(loose.iter().filter(|card| self.live(**card)).map(|card| self.loose_text(*card)));
        let mut rest: Vec<usize> = hidden.to_vec();
        for (round, tokens) in self.rounds().into_iter().enumerate() {
            for member in self.side_members() {
                let mine: Vec<usize> = rest
                    .iter()
                    .copied()
                    .filter(|card| self.can_draw(member, *card) && self.first_round(*card) <= round + 1)
                    .take(tokens)
                    .collect();
                if mine.is_empty() {
                    continue;
                }
                rest.retain(|card| !mine.contains(card));
                let names: Vec<String> = mine.iter().map(|card| self.card_names[*card].clone()).collect();
                lines.push(format!(
                    "調査 {}: {} が{}を引き、公開しない",
                    round + 1,
                    self.players[member],
                    quoted(&names)
                ));
            }
        }
        if !left.is_empty() {
            let names: Vec<String> = left.iter().map(|card| self.card_names[*card].clone()).collect();
            lines.push(format!("{}は、トークンが足りず、誰にも引かれない", quoted(&names)));
        }
        lines.push(match removed.is_empty() {
            true => "引けるカードはすべて引かれ、公開される".to_string(),
            false => format!(
                "ほかの {} 人は、残りのカードをすべて引いて公開する",
                self.others().len()
            ),
        });
        lines.push(format!("投票: {outcome}"));
        format!("反例の進行:\n{}", lines.join("\n"))
    }

    fn card_related(&self, cards: &[usize], label: &str) -> Vec<Related> {
        cards
            .iter()
            .map(|card| Related {
                file: CARDS_FILE.to_string(),
                line: self.card_lines[*card],
                mark: self.card_names[*card].clone(),
                label: label.to_string(),
            })
            .collect()
    }

    fn missing_text(&self, removed: &[usize], group: &[usize]) -> Vec<String> {
        let why = self.derive(&self.mask(removed), group);
        let mut notes = Vec::new();
        for rule in self.rules.iter().filter(|rule| rule.conclusion == self.goal && rule.defeaters.is_empty()) {
            for premise in rule.premises.iter().filter(|premise| why[**premise].is_none()) {
                let cards: Vec<String> = (0..self.gives.len())
                    .filter(|card| self.gives[*card].contains(premise))
                    .map(|card| self.card_names[card].clone())
                    .collect();
                let source = match cards.is_empty() {
                    true => "示すカードがない".to_string(),
                    false => format!("示すカードは{}だけで、どれも見えない", quoted(&cards)),
                };
                notes.push(format!(
                    "足りない事実: 「{}」({source}。{DEDUCTIONS_FILE}:{} の根拠)",
                    self.facts[*premise], rule.line
                ));
            }
        }
        notes.dedup();
        notes
    }

    fn family_text(&self, derivations: &[Vec<(usize, Why)>], budget: usize) -> String {
        let remaining = self.remaining();
        let cardless = derivations.iter().any(|steps| self.support(steps).is_empty());
        let fixed = derivations
            .iter()
            .any(|steps| self.support(steps).iter().all(|card| !self.removable(*card, remaining)));
        match (cardless, fixed) {
            (true, _) => "カードを 1 枚も使わない導出がある".to_string(),
            (false, true) => "犯人側が隠せないカードだけを使う導出がある".to_string(),
            _ => format!(
                "犯人に届く導出を {} 本示した。どの {budget} 枚を除いても 1 本は残る",
                derivations.len()
            ),
        }
    }

    fn certificate_model(&self) -> Value {
        json!({
            "players": self.players,
            "culprit": self.players[self.culprit],
            "goal": self.facts[self.goal],
            "budget": self.budget(),
            "remaining": self.remaining(),
            "rounds": self.rounds(),
            "give": self.give,
            "powers": self.players.iter().enumerate().map(|(player, name)| json!({
                "player": name,
                "power": self.power.get(player).copied().unwrap_or(0),
            })).collect::<Vec<_>>(),
            "actions": self.actions.iter().map(|spec| spec.certificate(self)).collect::<Vec<_>>(),
            "cards": self.card_names.iter().zip(&self.gives).enumerate().map(|(card, (name, gives))| json!({
                "name": name,
                "power": self.card_power.get(card).copied().unwrap_or(0),
                "gives": gives.iter().map(|fact| &self.facts[*fact]).collect::<Vec<_>>(),
                "after": self.traits(card).prereq.map(|link| &self.card_names[link]),
                "gone": self.traits(card).gone,
                "free": self.free(card),
                "fixed": !self.can_hide(card),
                "round": self.first_round(card),
                "only": self.traits(card).only.as_ref().map(|only| self.names(only)),
            })).collect::<Vec<_>>(),
            "known": self.players.iter().zip(&self.known).map(|(player, facts)| json!({
                "player": player,
                "facts": facts.iter().map(|fact| &self.facts[*fact]).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "rules": self.rules.iter().map(|rule| json!({
                "premises": rule.premises.iter().map(|fact| &self.facts[*fact]).collect::<Vec<_>>(),
                "conclusion": self.facts[rule.conclusion],
                "defeaters": rule.defeaters.iter().map(|fact| &self.facts[*fact]).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    pub(crate) fn steps_json(&self, steps: &[(usize, Why)]) -> Value {
        Value::Array(
            steps
                .iter()
                .map(|(fact, why)| match why {
                    Why::Card(card) => json!({"fact": self.facts[*fact], "by": "card", "card": self.card_names[*card]}),
                    Why::Known(player) => json!({"fact": self.facts[*fact], "by": "known", "player": self.players[*player]}),
                    Why::Rule(rule) => json!({"fact": self.facts[*fact], "by": "rule", "rule": rule}),
                })
                .collect(),
        )
    }

    fn names(&self, players: &[usize]) -> Vec<&String> {
        players.iter().map(|player| &self.players[*player]).collect()
    }

    fn fact_names(&self, facts: &[usize]) -> Vec<&String> {
        facts.iter().map(|fact| &self.facts[*fact]).collect()
    }

    fn robust_claim(
        &self,
        name: &str,
        group: &[usize],
        targets: &[usize],
        keep: &[usize],
        derivations: &[Vec<(usize, Why)>],
    ) -> Value {
        json!({
            "claim": "robust",
            "name": name,
            "group": self.names(group),
            "budget": self.budget(),
            "targets": self.fact_names(targets),
            "keep_facts": self.fact_names(keep),
            "derivations": derivations.iter().map(|steps| self.steps_json(steps)).collect::<Vec<_>>(),
        })
    }

    fn cut_claim(&self, name: &str, group: &[usize], targets: &[usize], keep: &[usize], removed: &[usize]) -> Value {
        let why = self.derive(&self.mask(removed), group);
        json!({
            "claim": "cut",
            "name": name,
            "group": self.names(group),
            "targets": self.fact_names(targets),
            "keep": keep.iter().map(|fact| self.steps_json(&self.steps(&why, *fact))).collect::<Vec<_>>(),
            "removed": removed.iter().map(|card| &self.card_names[*card]).collect::<Vec<_>>(),
            "closed": (0..self.facts.len()).filter(|fact| why[*fact].is_some()).map(|fact| &self.facts[fact]).collect::<Vec<_>>(),
        })
    }
}

fn minimize(mut family: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    family.sort_by_key(|cut| cut.len());
    family.dedup();
    let mut kept: Vec<Vec<usize>> = Vec::new();
    for cut in family {
        if !kept.iter().any(|small| small.iter().all(|card| cut.contains(card))) {
            kept.push(cut);
        }
    }
    kept
}

fn product(model: &Model, left: &[Vec<usize>], right: &[Vec<usize>], budget: usize) -> Vec<Vec<usize>> {
    let mut family = Vec::new();
    for a in left {
        for b in right {
            let mut cut = a.clone();
            cut.extend(b.iter().filter(|card| !a.contains(card)));
            if model.cost(&cut) <= budget {
                cut.sort_unstable();
                family.push(cut);
            }
        }
    }
    minimize(family)
}

struct Cutter<'a> {
    model: &'a Model,
    known: Vec<bool>,
    budget: usize,
    givers: Vec<Vec<usize>>,
    makers: Vec<Vec<usize>>,
    memo: HashMap<usize, Vec<Vec<usize>>>,
    path: Vec<usize>,
    overflow: bool,
}

impl<'a> Cutter<'a> {
    fn new(model: &'a Model, group: &[usize], budget: usize) -> Self {
        let mut known = vec![false; model.facts.len()];
        for player in group {
            for fact in &model.known[*player] {
                known[*fact] = true;
            }
        }
        let mut givers = vec![Vec::new(); model.facts.len()];
        for (card, facts) in model.gives.iter().enumerate() {
            if !model.live(card) {
                continue;
            }
            for fact in facts {
                if !givers[*fact].contains(&card) {
                    givers[*fact].push(card);
                }
            }
        }
        let mut makers = vec![Vec::new(); model.facts.len()];
        for (index, rule) in model.rules.iter().enumerate().filter(|(_, rule)| rule.defeaters.is_empty()) {
            makers[rule.conclusion].push(index);
        }
        Self {
            model,
            known,
            budget,
            givers,
            makers,
            memo: HashMap::new(),
            path: Vec::new(),
            overflow: false,
        }
    }

    fn cuts(&mut self, fact: usize) -> (Vec<Vec<usize>>, bool) {
        if self.known[fact] {
            return (Vec::new(), true);
        }
        if let Some(family) = self.memo.get(&fact) {
            return (family.clone(), true);
        }
        let mut family: Vec<Vec<usize>> = vec![Vec::new()];
        for card in self.givers[fact].clone() {
            let options: Vec<Vec<usize>> = self.model.chain(card).into_iter().map(|link| vec![link]).collect();
            family = product(self.model, &family, &options, self.budget);
        }
        let mut clean = true;
        self.path.push(fact);
        for rule in self.makers[fact].clone() {
            if family.is_empty() {
                break;
            }
            let premises = self.model.rules[rule].premises.clone();
            if premises.iter().any(|premise| self.path.contains(premise)) {
                clean = false;
                continue;
            }
            let mut broken: Vec<Vec<usize>> = Vec::new();
            for premise in premises {
                let (cuts, premise_clean) = self.cuts(premise);
                clean &= premise_clean;
                broken.extend(cuts);
            }
            family = product(self.model, &family, &minimize(broken), self.budget);
            if family.len() > NODE_LIMIT {
                self.overflow = true;
                family.truncate(NODE_LIMIT);
            }
        }
        self.path.pop();
        if clean {
            self.memo.insert(fact, family.clone());
        }
        (family, clean)
    }
}

pub fn build(game: &Game, persons: &[Person], diagnostics: &mut Vec<Diagnostic>) -> Option<Model> {
    let players: Vec<String> = persons
        .iter()
        .filter(|person| person.role.contains(PLAYER_ROLE))
        .map(|person| person.name.clone())
        .collect();
    let mut ready = true;
    let mut missing = |item: &str| {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "rules-missing",
            file: RULES_FILE.to_string(),
            line: 1,
            message: format!("{RULES_FILE} に「{item}」の行がない。プレイの進行を検査できない"),
            ..Default::default()
        });
    };
    if game.rules.phases.is_empty() {
        missing("進行");
        ready = false;
    }
    if game.rules.culprit.is_none() {
        missing("犯人");
        ready = false;
    }
    if let Some((count, line)) = game.rules.player_count
        && count != players.len()
    {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "player-count",
            file: RULES_FILE.to_string(),
            line,
            message: format!(
                "プレイヤーの人数は {count} 人と書かれているが、{PERSONS_FILE} で役割が「{PLAYER_ROLE}」の人物は {} 人いる",
                players.len()
            ),
            mark: count.to_string(),
            ..Default::default()
        });
    }
    let culprit_name = game.rules.culprit.as_deref()?;
    let Some(culprit) = players.iter().position(|player| player == culprit_name) else {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "culprit-not-player",
            file: RULES_FILE.to_string(),
            line: game.rules.culprit_line,
            message: format!("犯人「{culprit_name}」は、役割が「{PLAYER_ROLE}」の人物ではない"),
            mark: culprit_name.to_string(),
            ..Default::default()
        });
        return None;
    };
    if !ready {
        return None;
    }

    let mut names = Interner::default();
    let mut intern = |name: &str| names.intern(name);
    let mut gives: Vec<Vec<usize>> = game
        .cards
        .iter()
        .map(|card| card.facts.iter().map(|fact| intern(fact)).collect())
        .collect();
    let mut known: Vec<Vec<usize>> = vec![Vec::new(); players.len()];
    for secret in &game.secrets {
        let fact = intern(&secret.text);
        for (position, player) in players.iter().enumerate() {
            if secret.knowers.contains(player) {
                known[position].push(fact);
            }
        }
        for name in &secret.cards {
            if let Some(card) = game.cards.iter().position(|card| &card.name == name)
                && !gives[card].contains(&fact)
            {
                gives[card].push(fact);
            }
        }
    }
    let conclusion_name = |conclusion: &Conclusion| match conclusion {
        Conclusion::Culprit(person) => culprit_fact(person),
        Conclusion::Fact(text) => text.clone(),
    };
    let conclusions: Vec<usize> = game
        .deductions
        .iter()
        .map(|rule| intern(&conclusion_name(&rule.conclusion)))
        .collect();
    let goal = intern(&culprit_fact(culprit_name));
    let mut rules = Vec::new();
    for deduction in &game.deductions {
        let conclusion = intern(&conclusion_name(&deduction.conclusion));
        let premises: Vec<usize> = deduction.premises.iter().map(|fact| intern(fact)).collect();
        let defeaters: Vec<usize> = deduction.defeaters.iter().map(|fact| intern(fact)).collect();
        if matches!(&deduction.conclusion, Conclusion::Culprit(person) if person != culprit_name)
            && defeaters.is_empty()
        {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "innocent-accused",
                file: DEDUCTIONS_FILE.to_string(),
                line: deduction.line,
                message: format!(
                    "無実の人物を犯人とする推理「{}」に、崩す事実が書かれていない",
                    deduction.text
                ),
                mark: deduction.text.clone(),
                label: format!("犯人は {culprit_name}({RULES_FILE}:{})", game.rules.culprit_line),
                help: vec![
                    "意図した誤った推理なら、「崩す事実」の列に、この推理が成り立たなくなる事実を書く".to_string(),
                ],
                ..Default::default()
            });
        }
        rules.push(Rule {
            line: deduction.line,
            text: deduction.text.clone(),
            premises,
            conclusion,
            defeaters,
        });
    }
    let facts = names.facts;
    let producible: HashSet<usize> = gives
        .iter()
        .flatten()
        .chain(known.iter().flatten())
        .chain(&conclusions)
        .copied()
        .collect();
    let known_names: Vec<String> = producible.iter().map(|fact| facts[*fact].clone()).collect();
    let mut unknown = false;
    for (deduction, rule) in game.deductions.iter().zip(&rules) {
        for fact in rule.premises.iter().chain(&rule.defeaters).filter(|fact| !producible.contains(fact)) {
            unknown = true;
            let name = &facts[*fact];
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "unknown-fact",
                file: DEDUCTIONS_FILE.to_string(),
                line: deduction.line,
                message: format!("事実「{name}」は、どのカードにも、{SECRETS_FILE} にも、推理の結論にもない"),
                mark: name.clone(),
                label: "この事実を得る方法がない".to_string(),
                help: match closest(name, &known_names) {
                    Some(candidate) => vec![format!("似た名前の事実がある: 「{candidate}」")],
                    None => vec![format!(
                        "{CARDS_FILE} の「示すこと」か、{SECRETS_FILE} の「秘密」に、同じ文で書く"
                    )],
                },
                ..Default::default()
            });
        }
    }
    if unknown {
        return None;
    }
    let position = |name: &str| players.iter().position(|player| player == name);
    let mut side = vec![false; players.len()];
    side[culprit] = true;
    for name in &game.rules.accomplices {
        match position(name) {
            Some(index) if index != culprit => side[index] = true,
            _ => diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "culprit-not-player",
                file: RULES_FILE.to_string(),
                line: game.rules.accomplices_line,
                message: format!("共犯者「{name}」は、犯人とは別の、役割が「{PLAYER_ROLE}」の人物でなければならない"),
                mark: name.clone(),
                ..Default::default()
            }),
        }
    }
    let traits: Vec<Traits> = game
        .cards
        .iter()
        .map(|card| {
            let listed: Option<Vec<usize>> = match &card.drawers {
                Drawers::Anyone => None,
                Drawers::Only(names) => Some(names.iter().filter_map(|name| position(name)).collect()),
                Drawers::Except(names) => Some(
                    (0..players.len())
                        .filter(|player| !names.contains(&players[*player]))
                        .collect(),
                ),
            };
            let holders: Option<Vec<usize>> = card.owner.as_ref().map(|owner| match game.rules.belongings {
                true => (0..players.len()).filter(|player| &players[*player] != owner).collect(),
                false => Vec::new(),
            });
            let only = match (listed, holders) {
                (Some(listed), Some(holders)) => {
                    Some(listed.into_iter().filter(|player| holders.contains(player)).collect())
                }
                (listed, holders) => listed.or(holders),
            };
            let barred: Vec<usize> = (0..players.len())
                .filter(|player| {
                    game.rules.own_room_closed
                        && persons
                            .iter()
                            .any(|person| person.name == players[*player] && person.room == card.place)
                })
                .collect();
            let only = match barred.is_empty() {
                true => only,
                false => Some(
                    only.unwrap_or_else(|| (0..players.len()).collect())
                        .into_iter()
                        .filter(|player| !barred.contains(player))
                        .collect(),
                ),
            };
            Traits {
                prereq: match &card.gate {
                    Gate::After(name) => game.cards.iter().position(|other| &other.name == name),
                    _ => None,
                },
                gate: match card.gate {
                    Gate::Investigation(round) => round as usize,
                    _ => 0,
                },
                only,
                must_open: card.disclosure == Disclosure::MustOpen,
                sealed: card.disclosure == Disclosure::Sealed,
                ..Default::default()
            }
        })
        .collect();
    let power: Vec<u32> = players
        .iter()
        .map(|player| persons.iter().find(|person| &person.name == player).map_or(0, |person| person.power))
        .collect();
    let actions = action::resolve(game, &players, culprit, &facts, diagnostics);
    let last_investigation = game.rules.phases.iter().rposition(|phase| matches!(phase, Phase::Investigate(_)));
    let whisper_after = game
        .rules
        .phases
        .iter()
        .enumerate()
        .any(|(index, phase)| *phase == Phase::Whisper && Some(index) > last_investigation);
    let mut model = Model {
        players,
        culprit,
        facts,
        card_names: game.cards.iter().map(|card| card.name.clone()).collect(),
        card_lines: game.cards.iter().map(|card| card.line).collect(),
        gives,
        known,
        rules,
        goal,
        phases: game.rules.phases.clone(),
        hide: game.rules.hide,
        side,
        traits,
        sealed_shown: game.rules.whisper != Some(false) && whisper_after,
        everyone_lies: game.rules.everyone_lies,
        power,
        card_power: game.cards.iter().map(|card| card.power).collect(),
        give: game.rules.give,
        actions,
        ..Default::default()
    };
    model.settle(game, diagnostics);
    Some(model)
}

impl Model {
    fn settle(&mut self, game: &Game, diagnostics: &mut Vec<Diagnostic>) {
        let cards = self.gives.len();
        let rounds = self.rounds();
        let mut reasons: Vec<Option<String>> = Vec::new();
        for card in 0..cards {
            let chain = self.chain(card);
            let traits = self.traits(card);
            let looped = self.traits(*chain.last().unwrap_or(&card)).prereq.is_some();
            reasons.push(if looped {
                Some("出る条件が、カードどうしで循環している".to_string())
            } else if traits.prereq.is_some_and(|link| self.traits(link).sealed) {
                Some("出る条件のカードが「公開できない」カードなので、公開されることがない".to_string())
            } else if traits.only.as_ref().is_some_and(|only| only.is_empty()) {
                Some(match (game.cards.get(card).and_then(|card| card.owner.as_ref()), game.rules.belongings) {
                    (Some(owner), false) => format!(
                        "{owner} の持ち物だが、{RULES_FILE} の「人の持ち物を調べる」が「できる」になっていない"
                    ),
                    _ => "引ける人がいない".to_string(),
                })
            } else if !rounds.is_empty() && traits.gate > rounds.len() {
                Some(format!(
                    "{} 回目の調査から出るが、調査は {} 回しかない",
                    traits.gate,
                    rounds.len()
                ))
            } else {
                None
            });
        }
        for card in 0..cards {
            let blocked = self.chain(card).into_iter().find(|link| reasons[*link].is_some());
            let Some(link) = blocked else { continue };
            let reason = match link == card {
                true => reasons[card].clone().unwrap_or_default(),
                false => format!("出る条件のカード「{}」が、引かれることがない", self.card_names[link]),
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "card-unreachable",
                file: CARDS_FILE.to_string(),
                line: self.card_lines[card],
                message: format!("カード「{}」は、どの進行でも引かれない。{reason}", self.card_names[card]),
                mark: self.card_names[card].clone(),
                help: vec!["見つかる場所、出る条件、引ける人のどれかを直す".to_string()],
                ..Default::default()
            });
            self.traits[card].gone = true;
        }
        let members = self.side_members();
        for card in 0..cards {
            self.traits[card].locked =
                self.traits[card].must_open || !members.iter().any(|member| self.can_draw(*member, card));
        }
        for card in 0..cards {
            if self.live(card) && self.deferrable(card) {
                self.traits[card].loose = true;
                self.deferred.push(card);
            }
        }
        let live = (0..cards).filter(|card| self.live(*card)).count();
        let field = live.saturating_sub(self.drawn_before_last());
        let restricted: Vec<usize> = (0..cards)
            .filter(|card| self.traits(*card).only.is_some() && self.live(*card))
            .collect();
        for card in &restricted {
            let drawers: Vec<usize> = (0..self.players.len()).filter(|player| self.can_draw(*player, *card)).collect();
            if drawers.iter().all(|player| self.on_side(*player)) {
                self.exclusive.push(*card);
                continue;
            }
            let rivals = (0..cards)
                .filter(|other| other != card && self.live(*other))
                .filter(|other| drawers.iter().any(|player| self.can_draw(*player, *other)))
                .count();
            let tokens = rounds.last().copied().unwrap_or(0) * drawers.len();
            if tokens <= rivals.min(field.saturating_sub(1)) {
                self.stranded.push(*card);
            }
        }
        for card in self.exclusive.iter().chain(&self.stranded) {
            self.traits[*card].loose = true;
        }
        for goal in &game.goals {
            let Some(owner) = self.players.iter().position(|player| player == &goal.person) else {
                continue;
            };
            if self.on_side(owner) {
                continue;
            }
            match &goal.condition {
                Condition::CardNotPublic(name) => {
                    let Some(card) = self.card_names.iter().position(|card| card == name) else {
                        continue;
                    };
                    self.protect.push((owner, card));
                    for secret in game.secrets.iter().filter(|secret| secret.cards.contains(name)) {
                        if let Some(fact) = self.facts.iter().position(|fact| fact == &secret.text) {
                            self.withheld.push((owner, fact));
                        }
                    }
                }
                Condition::FactNotPublic(text) => {
                    let Some(fact) = self.facts.iter().position(|fact| fact == text) else {
                        continue;
                    };
                    self.withheld.push((owner, fact));
                    for card in 0..cards {
                        if self.gives[card].contains(&fact) {
                            self.protect.push((owner, card));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn with_traits(&self) -> Model {
        let mut view = self.clone();
        view.traits.resize(view.gives.len(), Traits::default());
        view
    }

    pub fn worst(&self) -> Model {
        self.with_traits()
    }

    fn loose_text(&self, card: usize) -> String {
        let name = &self.card_names[card];
        if self.exclusive.contains(&card) {
            format!("「{name}」を引けるのは犯人側だけで、引かれないまま残る")
        } else if self.stranded.contains(&card) {
            format!("「{name}」は、引ける人がほかのカードにトークンを使い、引かれないまま残る")
        } else {
            format!("「{name}」は、出る条件のカードが公開されるのが遅く、引かれないまま残る")
        }
    }

    pub fn cards_only(&self) -> Model {
        let mut view = self.worst();
        if self.sealed_shown {
            return view;
        }
        for card in 0..view.gives.len() {
            if view.traits[card].sealed && !view.traits[card].gone {
                view.traits[card].gone = true;
                view.notes.push(format!(
                    "「{}」は公開できないカードで、最後の調査のあとに密談がないので、ほかの人は見られない",
                    self.card_names[card]
                ));
            }
        }
        view
    }

    pub fn kept(&self) -> Option<Model> {
        let mut view = self.worst();
        let mut changed = false;
        for (owner, card) in &self.protect {
            let traits = &view.traits[*card];
            if traits.gone || traits.must_open || !(self.hide || traits.sealed) || !self.can_draw(*owner, *card) {
                continue;
            }
            view.traits[*card].gone = true;
            view.notes.push(format!(
                "{} は、目標のために「{}」を引いて、公開しない",
                self.players[*owner], self.card_names[*card]
            ));
            changed = true;
        }
        for (owner, fact) in &self.withheld {
            if view.known[*owner].contains(fact) {
                view.known[*owner].retain(|known| known != fact);
                view.notes.push(format!(
                    "{} は、目標のために「{}」を話さない",
                    self.players[*owner], self.facts[*fact]
                ));
                changed = true;
            }
        }
        changed.then_some(view)
    }

    fn removed_related(&self, removed: &[usize]) -> Vec<Related> {
        let hider = match self.side_members().len() {
            1 => "犯人が隠せる",
            _ => "犯人側が隠せる",
        };
        removed
            .iter()
            .map(|card| Related {
                file: CARDS_FILE.to_string(),
                line: self.card_lines[*card],
                mark: self.card_names[*card].clone(),
                label: match (self.traits(*card).loose, self.can_hide(*card)) {
                    (true, _) => "引かれないまま残ることがある".to_string(),
                    (false, true) => hider.to_string(),
                    (false, false) => "引かれないまま残る".to_string(),
                },
            })
            .collect()
    }

    fn removal_help(&self, removed: &[usize], hider: &str) -> Vec<String> {
        let mut kinds: [Vec<String>; 5] = Default::default();
        for card in removed {
            let kind = match (self.traits(*card).loose, self.can_hide(*card)) {
                (false, true) => 0,
                (true, _) if self.exclusive.contains(card) => 1,
                (true, _) if self.stranded.contains(card) => 2,
                (true, _) => 3,
                (false, false) => 4,
            };
            kinds[kind].push(self.card_names[*card].clone());
        }
        let [hideable, exclusive, stranded, deferred, short] = kinds;
        [
            (
                hideable,
                format!("{hider}が隠せるカード"),
                format!("{CARDS_FILE} の「公開」の列に「必ず公開」と書く"),
            ),
            (
                exclusive,
                format!("引けるのが{hider}だけのカード"),
                format!("{CARDS_FILE} の「引ける人」を直す"),
            ),
            (
                stranded,
                "引ける人が限られて残るカード".to_string(),
                format!("{CARDS_FILE} の「引ける人」の制限を外すか、持ち物や自室でない場所に置く"),
            ),
            (
                deferred,
                "出る条件で遅れて残るカード".to_string(),
                format!("{CARDS_FILE} の「出る条件」を外す"),
            ),
            (
                short,
                "トークン不足で残るカード".to_string(),
                "カードの枚数・トークン・出る条件を見直す".to_string(),
            ),
        ]
        .into_iter()
        .filter(|(names, _, _)| !names.is_empty())
        .map(|(names, what, fix)| format!("{what}{}は、{fix}", quoted(&names)))
        .collect()
    }
}

fn view_certificate(name: &str, view: &Model, claims: Vec<Value>) -> Value {
    json!({"name": name, "model": view.certificate_model(), "claims": claims})
}

fn limit_warning(what: &str, line: usize) -> Diagnostic {
    Diagnostic {
        severity: Severity::Warning,
        code: "proof-limit",
        file: DEDUCTIONS_FILE.to_string(),
        line,
        message: format!("{what}を調べ切れなかった。調べる組が {NODE_LIMIT} を超えた"),
        ..Default::default()
    }
}

pub fn check(game: &Game, base: &Model) -> Outcome {
    let view = base.worst();
    let model = &view;
    let mut diagnostics = Vec::new();
    let mut proved = Vec::new();
    let mut claims = Vec::new();
    let mut views: Vec<Value> = Vec::new();
    let culprit = &model.players[model.culprit];
    let goal_text = &model.facts[model.goal];
    let others = model.others();
    let budget = model.budget();
    let all_visible = vec![true; model.gives.len()];
    let goal_rule = model.rules.iter().find(|rule| rule.conclusion == model.goal && rule.defeaters.is_empty());
    let (goal_file, goal_line, goal_mark) = match goal_rule {
        Some(rule) => (DEDUCTIONS_FILE, rule.line, rule.text.clone()),
        None => (RULES_FILE, game.rules.culprit_line, culprit.clone()),
    };
    let at_goal = |severity: Severity, code: &'static str, message: String| Diagnostic {
        severity,
        code,
        file: goal_file.to_string(),
        line: goal_line,
        message,
        mark: goal_mark.clone(),
        ..Default::default()
    };

    let has_whisper = model.phases.contains(&Phase::Whisper);
    if has_whisper && game.rules.whisper == Some(false) {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: "rules-conflict",
            file: RULES_FILE.to_string(),
            line: game.rules.phases_line,
            message: "進行に密談のフェーズがあるが、「密談」は「できない」と書かれている".to_string(),
            mark: "密談".to_string(),
            related: vec![Related {
                file: RULES_FILE.to_string(),
                line: game.rules.whisper_line,
                mark: "できない".to_string(),
                label: "密談を禁じている".to_string(),
            }],
            help: vec!["進行から密談を外すか、「密談」を「できる」にする".to_string()],
            ..Default::default()
        });
    }
    let members = model.side_members();
    let hider = match members.len() {
        1 => "犯人",
        _ => "犯人側",
    };
    if others.len() <= members.len() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "vote-not-decisive",
            file: RULES_FILE.to_string(),
            line: game.rules.culprit_line,
            message: format!(
                "犯人側が {} 人、それ以外が {} 人なので、犯人側以外の全員が犯人に投票しても、最多票にならないことがある",
                members.len(),
                others.len()
            ),
            mark: culprit.clone(),
            help: vec!["共犯者を減らすか、プレイヤーを増やす".to_string()],
            ..Default::default()
        });
    }

    if model.remaining() > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "card-may-remain",
            file: RULES_FILE.to_string(),
            line: game.rules.phases_line,
            message: match model.least_left() == model.remaining() {
                true => format!(
                    "カードが {} 枚あるが、調査のトークンは全員で {} 個しかない。どの進行でも {} 枚が引かれないまま残る",
                    model.gives.len(),
                    model.tokens_per_player() * model.players.len(),
                    model.remaining()
                ),
                false => format!(
                    "カードが出る時期と、調査ごとのトークンの数が合わない。最大で {} 枚が引かれないまま残る(カード {} 枚、トークンは全員で {} 個)",
                    model.remaining(),
                    model.gives.len(),
                    model.tokens_per_player() * model.players.len()
                ),
            },
            label: format!("1 人あたり {} 個", model.tokens_per_player()),
            help: vec!["トークンを増やすか、カードを減らす。残ってよいなら、残っても解けることを下の検査で確かめる".to_string()],
            ..Default::default()
        });
    } else {
        let loose = (0..model.gives.len()).filter(|card| model.traits(*card).loose).count();
        proved.push(match loose {
            0 => format!(
                "すべてのカードが引かれる(カード {} 枚、トークンは全員で {} 個)",
                model.gives.len(),
                model.tokens_per_player() * model.players.len()
            ),
            _ => format!(
                "トークンは足りている(カード {} 枚、トークンは全員で {} 個)。出る条件や引ける人の制限で引かれないまま残りうる {loose} 枚は、残る場合も調べる",
                model.gives.len(),
                model.tokens_per_player() * model.players.len()
            ),
        });
    }

    let reach = model.derive(&all_visible, &others);
    if !game.has_deductions {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "no-deductions",
            file: RULES_FILE.to_string(),
            line: game.rules.culprit_line,
            message: format!("{DEDUCTIONS_FILE} がないので、犯人を特定できるかどうかは検査しない"),
            mark: culprit.clone(),
            help: vec![format!("{DEDUCTIONS_FILE} に、結論・根拠・崩す事実の表を書く")],
            ..Default::default()
        });
    } else if reach[model.goal].is_none() {
        let mut diagnostic = at_goal(
            Severity::Error,
            "unsolvable",
            format!("すべてのカードを公開し、{hider}以外の全員が正直に話しても、「{goal_text}」に届かない"),
        );
        diagnostic.notes = match goal_rule {
            Some(_) => model.missing_text(&[], &others),
            None => vec![format!("{DEDUCTIONS_FILE} に、結論が「{goal_text}」の行がない")],
        };
        diagnostic.help = vec![format!(
            "足りない事実を、カードの「示すこと」か、{hider}以外が知っている事実として {SECRETS_FILE} に書く"
        )];
        claims.push(model.cut_claim("犯人に届かない", &others, &[model.goal], &[], &[]));
        diagnostics.push(diagnostic);
    } else {
        proved.push(format!("推理が「{goal_text}」に届く"));
        let honest = model.prove(&others, budget, &[model.goal], &[]);
        match &honest {
            Search::Proved(derivations) => {
                proved.push(format!(
                    "{hider}がカードを {} 枚まで隠しても、ほかの全員が正直に話せば犯人を特定できる({})",
                    model.hidden_limit(),
                    model.family_text(derivations, budget)
                ));
                claims.push(model.robust_claim("正直に話せば解ける", &others, &[model.goal], &[], derivations));
            }
            Search::Refuted(removed) => {
                let mut diagnostic = at_goal(
                    Severity::Error,
                    "unsolvable-if-hidden",
                    format!("{hider}がカードを隠すと、ほかの全員が正直に話しても犯人を特定できない進行がある"),
                );
                diagnostic.label = "この結論に届かなくなる".to_string();
                diagnostic.related = model.removed_related(removed);
                diagnostic.notes = vec![model.run_text(removed, &format!("「{goal_text}」に届く導出がない"))];
                diagnostic.notes.extend(model.missing_text(removed, &others));
                diagnostic.help = model.removal_help(removed, hider);
                diagnostic.help.push(format!(
                    "同じ事実を別のカードにも書くか、{hider}以外のプレイヤーが最初から知っている事実として {SECRETS_FILE} に書く"
                ));
                claims.push(model.cut_claim("正直に話しても解けない", &others, &[model.goal], &[], removed));
                diagnostics.push(diagnostic);
            }
            Search::Limit => diagnostics.push(limit_warning(&format!("{hider}がカードを隠しても解けるか"), goal_line)),
        }
        if matches!(honest, Search::Proved(_)) {
            let open = base.cards_only();
            let open_budget = open.budget();
            let mut open_claims = Vec::new();
            match base.everyone_lies {
                false => match open.prove(&[], open_budget, &[open.goal], &[]) {
                    Search::Proved(derivations) => {
                        proved.push(format!(
                            "公開されたカードだけでも犯人を特定できる(導出 {} 本)",
                            derivations.len()
                        ));
                        open_claims.push(open.robust_claim("カードだけで解ける", &[], &[open.goal], &[], &derivations));
                    }
                    Search::Refuted(removed) => {
                        let mut diagnostic = at_goal(
                            Severity::Info,
                            "needs-testimony",
                            "公開されたカードだけでは犯人を特定できない進行がある。ハンドアウトの内容を正直に話せば特定できる".to_string(),
                        );
                        diagnostic.related = open.removed_related(&removed);
                        diagnostic.notes = vec![open.run_text(&removed, "公開されたカードだけでは犯人に届かない")];
                        open_claims.push(open.cut_claim("カードだけでは解けない", &[], &[open.goal], &[], &removed));
                        diagnostics.push(diagnostic);
                    }
                    Search::Limit => {}
                },
                true => {
                    let mut failing: Vec<(usize, Vec<usize>)> = Vec::new();
                    let mut limited = false;
                    for player in &others {
                        let name = &open.players[*player];
                        match open.prove(&[*player], open_budget, &[open.goal], &[]) {
                            Search::Proved(derivations) => open_claims.push(open.robust_claim(
                                &format!("{name} は自分の知識とカードで解ける"),
                                &[*player],
                                &[open.goal],
                                &[],
                                &derivations,
                            )),
                            Search::Refuted(removed) => {
                                open_claims.push(open.cut_claim(
                                    &format!("{name} は自分の知識とカードでは解けない"),
                                    &[*player],
                                    &[open.goal],
                                    &[],
                                    &removed,
                                ));
                                failing.push((*player, removed));
                            }
                            Search::Limit => limited = true,
                        }
                    }
                    match (failing.first(), limited) {
                        (Some((player, removed)), _) => {
                            let names: Vec<String> =
                                failing.iter().take(3).map(|(player, _)| open.players[*player].clone()).collect();
                            let mut diagnostic = at_goal(
                                Severity::Error,
                                "unsolvable-without-trust",
                                format!(
                                    "全員が嘘をつけるルールなので、ほかの人の話は根拠にならない。{} 人は、自分のハンドアウトと見えるカードだけでは犯人を特定できない({} など)",
                                    failing.len(),
                                    names.join("、")
                                ),
                            );
                            diagnostic.related = vec![Related {
                                file: RULES_FILE.to_string(),
                                line: game.rules.liars_line,
                                mark: "全員".to_string(),
                                label: "証言を根拠にできない".to_string(),
                            }];
                            diagnostic.notes = vec![open.run_text(
                                removed,
                                &format!("{} は「{goal_text}」に届かない", open.players[*player]),
                            )];
                            diagnostic.notes.extend(open.missing_text(removed, &[*player]));
                            diagnostic.help = vec![
                                "根拠の事実を、公開されるカードに書く。または「嘘をつける人」を「犯人だけ」にする".to_string(),
                            ];
                            diagnostics.push(diagnostic);
                        }
                        (None, true) => diagnostics.push(limit_warning("自分の知識とカードだけで解けるか", goal_line)),
                        (None, false) => proved.push(format!(
                            "全員が嘘をつけるルールでも、{hider}以外の {} 人はそれぞれ、自分のハンドアウトと見えるカードだけで犯人を特定できる",
                            others.len()
                        )),
                    }
                }
            }
            views.push(view_certificate("公開されたカードだけの場合", &open, open_claims));
        }
        if matches!(honest, Search::Proved(_))
            && let Some(kept) = base.kept()
        {
            let group = kept.others();
            match kept.prove(&group, kept.budget(), &[kept.goal], &[]) {
                Search::Proved(derivations) => {
                    proved.push(format!(
                        "{hider}以外のプレイヤーが、目標で守るカードと秘密({} 件)を隠し通しても、犯人を特定できる",
                        kept.notes.len() - model.notes.len()
                    ));
                    let claim = kept.robust_claim("目標のために隠しても解ける", &group, &[kept.goal], &[], &derivations);
                    views.push(view_certificate("目標のために隠す場合", &kept, vec![claim]));
                }
                Search::Refuted(removed) => {
                    let mut diagnostic = at_goal(
                        Severity::Warning,
                        "unsolvable-if-kept",
                        format!("{hider}以外のプレイヤーが、自分の目標のためにカードや秘密を隠し通すと、犯人を特定できない進行がある"),
                    );
                    diagnostic.related = kept.removed_related(&removed);
                    diagnostic.notes = vec![kept.run_text(&removed, &format!("「{goal_text}」に届く導出がない"))];
                    diagnostic.notes.extend(kept.missing_text(&removed, &group));
                    diagnostic.help = vec![
                        "推理の根拠を、目標で守られていないカードや、ほかの人の知識にも置く。意図した葛藤なら、このままでよい".to_string(),
                    ];
                    let claim = kept.cut_claim("目標のために隠すと解けない", &group, &[kept.goal], &[], &removed);
                    views.push(view_certificate("目標のために隠す場合", &kept, vec![claim]));
                    diagnostics.push(diagnostic);
                }
                Search::Limit => diagnostics.push(limit_warning("目標のために隠しても解けるか", goal_line)),
            }
        }

        let mut standing = 0;
        let misleading: Vec<&Rule> = model.rules.iter().filter(|rule| !rule.defeaters.is_empty()).collect();
        for rule in &misleading {
            match model.prove(&others, budget, &rule.defeaters, &rule.premises) {
                Search::Proved(derivations) => {
                    claims.push(model.robust_claim(
                        &format!("誤った推理「{}」は崩れる", rule.text),
                        &others,
                        &rule.defeaters,
                        &rule.premises,
                        &derivations,
                    ));
                }
                Search::Refuted(removed) => {
                    standing += 1;
                    let defeaters: Vec<String> = rule.defeaters.iter().map(|f| model.facts[*f].clone()).collect();
                    diagnostics.push(Diagnostic {
                        severity: Severity::Error,
                        code: "misleading-stands",
                        file: DEDUCTIONS_FILE.to_string(),
                        line: rule.line,
                        message: format!("誤った推理「{}」が、崩されないまま投票になる進行がある", rule.text),
                        mark: rule.text.clone(),
                        label: "根拠がそろい、崩す事実が誰にも分からない".to_string(),
                        related: model.removed_related(&removed),
                        notes: vec![model.run_text(
                            &removed,
                            &format!("根拠はそろうが、崩す事実{}に届かない", quoted(&defeaters)),
                        )],
                        help: vec![format!(
                            "崩す事実を、{hider}以外のプレイヤーが最初から知っている事実として {SECRETS_FILE} に書くか、別のカードにも書く"
                        )],
                    });
                    claims.push(model.cut_claim(
                        &format!("誤った推理「{}」が残る", rule.text),
                        &others,
                        &rule.defeaters,
                        &rule.premises,
                        &removed,
                    ));
                }
                Search::Limit => diagnostics.push(limit_warning("誤った推理が崩れるか", rule.line)),
            }
        }
        if standing == 0 && !misleading.is_empty() {
            proved.push(format!(
                "誤った推理 {} 件は、{hider}がどう隠しても、投票までに崩せる",
                misleading.len()
            ));
        }

        let relevant = model.relevant_cards();
        let limit = model.first_tokens();
        let mut early_found = false;
        let mut tried_limit = false;
        let mut same_cards: HashMap<Vec<usize>, Vec<String>> = HashMap::new();
        let tries: Vec<(usize, Vec<usize>, Result<Option<Vec<usize>>, usize>)> = others
            .iter()
            .map(|player| {
                let own = model.first_cards(*player, &relevant);
                let found = model.early(*player, &own, limit);
                (*player, own, found)
            })
            .collect();
        for (player, _, found) in &tries {
            if let Ok(Some(own)) = found {
                same_cards.entry(own.clone()).or_default().push(model.players[*player].clone());
            }
        }
        let mut reported: HashSet<Vec<usize>> = HashSet::new();
        for (player, drawable, found) in &tries {
            match found.clone() {
                Ok(Some(own)) if !reported.insert(own.clone()) => {}
                Ok(Some(own)) => {
                    early_found = true;
                    let mut visible = vec![false; model.gives.len()];
                    for card in &own {
                        visible[*card] = true;
                    }
                    let why = model.derive(&visible, &[*player]);
                    let steps = model.steps(&why, model.goal);
                    let name = &model.players[*player];
                    let mut diagnostic = match own.is_empty() {
                        true => at_goal(
                            Severity::Error,
                            "solved-at-start",
                            format!("{name} は、ハンドアウトを読んだ時点で犯人を確定できる"),
                        ),
                        false => at_goal(
                            Severity::Warning,
                            "early-solve",
                            format!(
                                "{name} は、最初の調査で自分が引くカード {} 枚だけで犯人を確定できる",
                                own.len()
                            ),
                        ),
                    };
                    diagnostic.related = model.card_related(&own, &format!("{name} が引く"));
                    diagnostic.notes = vec![format!("{name} の導出:\n{}", model.steps_text(&steps))];
                    let same = &same_cards[&own];
                    if same.len() > 1 {
                        diagnostic.notes.push(format!(
                            "同じカードで確定できるプレイヤーが、ほかに {} 人いる({} など)",
                            same.len() - 1,
                            same[1..].iter().take(3).cloned().collect::<Vec<_>>().join("、")
                        ));
                    }
                    diagnostic.help = vec![format!(
                        "根拠の事実を、ほかのプレイヤーだけが知る事実や、別のカードに分ける"
                    )];
                    claims.push(json!({
                        "claim": "early",
                        "player": name,
                        "cards": own.iter().map(|card| &model.card_names[*card]).collect::<Vec<_>>(),
                        "derivation": model.steps_json(&steps),
                    }));
                    diagnostics.push(diagnostic);
                }
                Ok(None) => claims.push(json!({
                    "claim": "no-early",
                    "player": model.players[*player],
                    "limit": limit,
                    "relevant": drawable.iter().map(|card| &model.card_names[*card]).collect::<Vec<_>>(),
                })),
                Err(_) => tried_limit = true,
            }
        }
        if tried_limit {
            diagnostics.push(limit_warning("1 人で早く解けないか", goal_line));
        } else if !early_found {
            proved.push(format!(
                "{hider}以外の {} 人の誰も、ハンドアウトと、最初の調査で自分が引くカード {limit} 枚だけでは犯人を確定できない(推理に関係するカードは {} 枚)",
                others.len(),
                relevant.len()
            ));
        }
    }

    let tokens = base.tokens_per_player();
    let whisper_ok = game.rules.whisper != Some(false) && (has_whisper || game.rules.whisper == Some(true));
    let mut unchecked = 0;
    for goal in &game.goals {
        let Some(owner) = base.players.iter().position(|player| player == &goal.person) else {
            unchecked += 1;
            continue;
        };
        let hiders: Vec<usize> = match base.on_side(owner) {
            true => base.side_members(),
            false => vec![owner],
        };
        let can_take = |card: usize| hiders.iter().any(|hider| base.can_draw(*hider, card));
        let fact_name = match &goal.condition {
            Condition::FactNotPublic(text) | Condition::FactPublic(text) | Condition::WhisperTo(_, text) => Some(text),
            _ => None,
        };
        let fact = fact_name.and_then(|text| base.facts.iter().position(|fact| fact == text));
        if let (Some(text), None) = (fact_name, fact) {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: "unknown-fact",
                file: GOALS_FILE.to_string(),
                line: goal.line,
                message: format!("目標の条件の事実「{text}」は、どのカードにも、{SECRETS_FILE} にも、推理の結論にもない"),
                mark: text.clone(),
                help: vec![format!("{CARDS_FILE} の「示すこと」か、{SECRETS_FILE} の「秘密」と、同じ文で書く")],
                ..Default::default()
            });
            continue;
        }
        let best = |fact: usize| {
            let mut group = base.others();
            if !group.contains(&owner) {
                group.push(owner);
            }
            base.derive(&all_visible, &group)[fact].is_some()
        };
        let card_of = |name: &String| base.card_names.iter().position(|card| card == name);
        let verdict: Option<(bool, String)> = match &goal.condition {
            Condition::CardNotPublic(name) => card_of(name).map(|card| {
                let traits = base.traits(card);
                let keep = !traits.gone && !traits.must_open && (base.hide || traits.sealed) && tokens > 0 && can_take(card);
                let left = traits.gone || traits.loose || base.remaining() > 0;
                let reason = if keep {
                    format!("{} が「{name}」を引いて、公開しないまま投票を迎える進行がある", goal.person)
                } else if left {
                    format!("「{name}」が引かれないまま残る進行がある")
                } else if traits.must_open {
                    format!("「{name}」は、引いたら必ず公開するカードである")
                } else if !can_take(card) {
                    format!("{} は「{name}」を引けず、ほかの人が引いて公開する", goal.person)
                } else {
                    "カードを隠せないルールで、すべてのカードが引かれるので、必ず公開される".to_string()
                };
                (keep || left, reason)
            }),
            Condition::Obtain(name) => card_of(name).map(|card| {
                let reachable = !base.traits(card).gone && tokens > 0;
                let own = reachable && base.can_draw(owner, card);
                let gift = reachable && game.rules.give;
                let reason = if own {
                    format!("{} は「{name}」を引ける", goal.person)
                } else if gift {
                    format!("ほかの人が「{name}」を引いて、{} に渡せる", goal.person)
                } else if !reachable {
                    format!("「{name}」は誰にも引けない")
                } else {
                    format!("{} は「{name}」を引けず、カードを渡すこともできない", goal.person)
                };
                (own || gift, reason)
            }),
            Condition::FactNotPublic(text) => fact.and_then(|fact| {
                let mut secret = base.worst();
                secret.culprit = hiders[0];
                secret.side = (0..base.players.len()).map(|player| hiders.contains(&player)).collect();
                for card in 0..secret.gives.len() {
                    secret.traits[card].locked = secret.traits[card].must_open || !can_take(card);
                }
                let group: Vec<usize> = base
                    .others()
                    .into_iter()
                    .filter(|player| !hiders.contains(player) && !base.withheld.contains(&(*player, fact)))
                    .collect();
                let name = format!("{} の目標「{}」", goal.person, goal.name);
                match secret.prove(&group, secret.budget(), &[fact], &[]) {
                    Search::Refuted(removed) => {
                        let reason = match removed.is_empty() {
                            true => format!("ほかの人の知識と、公開されるカードからは、「{text}」に届かない"),
                            false => format!(
                                "{}が公開されず、{} が黙っていれば、「{text}」は公開されない",
                                quoted(&removed.iter().map(|card| base.card_names[*card].clone()).collect::<Vec<_>>()),
                                goal.person
                            ),
                        };
                        let claim = secret.cut_claim(&name, &group, &[fact], &[], &removed);
                        views.push(view_certificate(&name, &secret, vec![claim]));
                        Some((true, reason))
                    }
                    Search::Proved(derivations) => {
                        let reason = format!(
                            "{} がどう隠しても、ほかの人の知識と公開されるカードから「{text}」に届く\n{}",
                            goal.person,
                            secret.steps_text(&derivations[0])
                        );
                        let claim = secret.robust_claim(&name, &group, &[fact], &[], &derivations);
                        views.push(view_certificate(&name, &secret, vec![claim]));
                        Some((false, reason))
                    }
                    Search::Limit => None,
                }
            }),
            Condition::FactPublic(text) => fact.map(|fact| match best(fact) {
                true => (true, format!("すべてのカードが公開され、{hider}以外が正直に話せば、「{text}」に届く")),
                false => (false, format!("すべてのカードが公開されても、「{text}」に届く導出がない")),
            }),
            Condition::WhisperTo(person, text) => fact.map(|fact| {
                let reason = if !whisper_ok {
                    format!("{RULES_FILE} の進行に密談がないか、密談が「できない」になっている")
                } else if !best(fact) {
                    format!("{} が「{text}」を知る方法がない", goal.person)
                } else if person == &goal.person {
                    "伝える相手が自分自身である".to_string()
                } else {
                    format!("{} は、密談で {person} に「{text}」を伝えられる", goal.person)
                };
                (whisper_ok && best(fact) && person != &goal.person, reason)
            }),
            Condition::NotCulprit(person) => Some((
                person != culprit,
                match person == culprit {
                    true => format!("{person} は犯人である({RULES_FILE}:{})", game.rules.culprit_line),
                    false => format!("{person} は犯人ではない"),
                },
            )),
            Condition::ActionSucceeds(name) => action::outcome_of(base, name).map(|(outcome, ranges)| {
                let reason = match outcome.success {
                    true => format!("アクション「{name}」が成功する進行がある(パワーの範囲: {ranges})"),
                    false => format!("アクション「{name}」は、どの進行でも成功しない(パワーの範囲: {ranges})"),
                };
                (outcome.success, reason)
            }),
            Condition::ActionFails(name) => action::outcome_of(base, name).map(|(outcome, ranges)| {
                let reason = match outcome.failure {
                    true => format!("アクション「{name}」が成功しない進行がある(パワーの範囲: {ranges})"),
                    false => format!("アクション「{name}」は、どの進行でも成功する(パワーの範囲: {ranges})"),
                };
                (outcome.failure, reason)
            }),
            Condition::VoteCulprit | Condition::NotAccused(_) => None,
        };
        let Some((achievable, reason)) = verdict else {
            unchecked += 1;
            continue;
        };
        let message = match (achievable, goal.declared_unachievable) {
            (false, false) => format!("{} の目標「{}」は達成できない", goal.person, goal.name),
            (true, true) => format!(
                "{} の目標「{}」は「達成できない目標」と書かれているが、達成できる",
                goal.person, goal.name
            ),
            _ => continue,
        };
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: match achievable {
                true => "goal-achievable",
                false => "goal-unachievable",
            },
            file: GOALS_FILE.to_string(),
            line: goal.line,
            message,
            mark: goal.text.clone(),
            notes: vec![reason],
            help: match achievable {
                true => vec!["条件を直すか、「達成できない目標」の注記を外す".to_string()],
                false => vec!["意図したものなら、条件に「(達成できない目標)」と書く".to_string()],
            },
            ..Default::default()
        });
    }
    let goal_errors = diagnostics.iter().filter(|d| d.code.starts_with("goal-")).count();
    if goal_errors == 0 && !game.goals.is_empty() {
        proved.push(format!(
            "目標 {} 件は、達成できるかどうかが宣言と合う(投票で決まる {unchecked} 件は調べない)",
            game.goals.len() - unchecked
        ));
    }

    let actions = action::check(game, base);
    diagnostics.extend(actions.diagnostics);
    proved.extend(actions.proved);
    claims.extend(actions.claims);

    Outcome {
        diagnostics,
        proved,
        certificate: Some(json!({"model": model.certificate_model(), "claims": claims, "views": views})),
    }
}

pub fn render(outcome: &Outcome, model: &Model) -> String {
    let mut out = String::from("\n## 推理とプレイの進行の証明\n\n");
    let members: Vec<String> = model
        .side_members()
        .into_iter()
        .filter(|member| *member != model.culprit)
        .map(|member| model.players[member].clone())
        .collect();
    out.push_str(&format!(
        "前提: プレイヤーは {} 人。犯人は {}{}。調査のトークンは 1 人あたり {} 個。カードは {} 枚。{}は {} 枚まで隠せる。\n\n",
        model.players.len(),
        model.players[model.culprit],
        match members.is_empty() {
            true => String::new(),
            false => format!("、共犯者は {}", members.join("、")),
        },
        model.tokens_per_player(),
        model.gives.len(),
        match members.is_empty() {
            true => "犯人",
            false => "犯人側",
        },
        model.worst().hidden_limit()
    ));
    out.push_str("補題: 公開されたカードと、全員に話された事実は、減らない。だから、投票の時点で見えないカードの組だけを調べる。密談で伝わる内容は、公開されうる内容の一部なので、最悪の場合の検査を変えない。\n\n");
    match outcome.proved.is_empty() {
        true => out.push_str("証明できた性質はない。\n"),
        false => {
            for line in &outcome.proved {
                out.push_str(&format!("- 証明済み: {line}\n"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::explore;
    use crate::scenario::Loader;
    use crate::verify;
    use std::fs;
    use std::path::{Path, PathBuf};

    const SAMPLE: &str = "../../examples/霧見館の遺言-v2";

    struct Random(u64);

    impl Random {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % bound as u64) as usize
        }
    }

    fn sample() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join(SAMPLE)
    }

    fn codes_of(dir: &Path) -> (Vec<&'static str>, Vec<String>) {
        let mut loader = Loader::new(dir);
        let world = loader.load_world().unwrap();
        let game = loader.load_game(&world.entities()).unwrap();
        let mut diagnostics = std::mem::take(&mut loader.diagnostics);
        let Some(model) = build(&game, &world.persons, &mut diagnostics) else {
            return (diagnostics.iter().map(|d| d.code).collect(), Vec::new());
        };
        let outcome = check(&game, &model);
        let verified = verify::verify(outcome.certificate.as_ref().unwrap()).unwrap();
        diagnostics.extend(outcome.diagnostics);
        (diagnostics.iter().map(|d| d.code).collect(), verified)
    }

    fn help_of(dir: &Path, code: &str) -> Vec<String> {
        let mut loader = Loader::new(dir);
        let world = loader.load_world().unwrap();
        let game = loader.load_game(&world.entities()).unwrap();
        let mut diagnostics = std::mem::take(&mut loader.diagnostics);
        let model = build(&game, &world.persons, &mut diagnostics).unwrap();
        check(&game, &model)
            .diagnostics
            .into_iter()
            .find(|diagnostic| diagnostic.code == code)
            .map(|diagnostic| diagnostic.help)
            .unwrap_or_default()
    }

    fn broken(name: &str, file: &str, old: &str, new: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mdm-play-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for entry in fs::read_dir(sample()).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
            }
        }
        let text = fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains(old), "{old} is not in {file}");
        fs::write(dir.join(file), text.replace(old, new)).unwrap();
        dir
    }

    #[test]
    fn sample_is_proved() {
        let (codes, verified) = codes_of(&sample());
        assert_eq!(codes, vec!["needs-testimony"]);
        assert!(verified.len() >= 6);
    }

    #[test]
    fn card_only_evidence_can_be_hidden() {
        let dir = broken(
            "hidden",
            "推理.md",
            "冴の手は温室で農薬のにおいがした、物置の鍵は事件の夜かかっていなかった",
            "手袋に農薬が付いている、物置の棚から農薬が 1 本なくなっている",
        );
        let (codes, _) = codes_of(&dir);
        assert!(codes.contains(&"unsolvable-if-hidden"));
        assert!(codes.contains(&"early-solve"));
    }

    #[test]
    fn help_for_a_card_the_culprit_can_hide_says_to_open_it() {
        let dir = broken(
            "hide-help",
            "推理.md",
            "冴の手は温室で農薬のにおいがした、物置の鍵は事件の夜かかっていなかった",
            "物置の棚から農薬が 1 本なくなっている",
        );
        let help = help_of(&dir, "unsolvable-if-hidden");
        assert_eq!(help.len(), 2, "{help:?}");
        assert!(help[0].contains("「空いた棚」") && help[0].contains("「公開」の列に「必ず公開」と書く"));
        assert!(help[1].starts_with("同じ事実を別のカードにも書くか"));
    }

    #[test]
    fn help_for_a_card_left_by_a_drawer_limit_says_to_lift_it() {
        let dir = broken(
            "stranded-help",
            "推理.md",
            "冴の手は温室で農薬のにおいがした、物置の鍵は事件の夜かかっていなかった",
            "手袋に農薬が付いている、物置の棚から農薬が 1 本なくなっている",
        );
        let help = help_of(&dir, "unsolvable-if-hidden");
        assert_eq!(help.len(), 2, "{help:?}");
        assert!(help[0].contains("「革の手袋」") && help[0].contains("引ける人"));
        assert!(help[0].contains("持ち物や自室でない場所に置く"));
        assert!(help[1].starts_with("同じ事実を別のカードにも書くか"));
    }

    #[test]
    fn help_for_removed_cards_is_given_by_kind() {
        use Phase::{Discuss, Investigate, Vote};
        let mut model = bare(5, 3, &[Investigate(1), Discuss, Vote], true);
        model.card_names = ["隠せる", "犯人だけ", "限られる", "遅れる", "足りない"].map(String::from).to_vec();
        model.traits = vec![Traits::default(); 5];
        model.traits[1].loose = true;
        model.exclusive = vec![1];
        model.traits[2].loose = true;
        model.stranded = vec![2];
        model.traits[3].loose = true;
        model.traits[4].locked = true;
        let help = model.removal_help(&[0, 1, 2, 3, 4], "犯人側");
        assert_eq!(help.len(), 5, "{help:?}");
        assert!(help[0].contains("犯人側が隠せるカード「隠せる」"));
        assert!(help[0].contains("カード.md の「公開」の列に「必ず公開」と書く"));
        assert!(help[1].contains("引けるのが犯人側だけのカード「犯人だけ」"));
        assert!(help[1].contains("カード.md の「引ける人」を直す"));
        assert!(help[2].contains("「限られる」"));
        assert!(help[2].contains("「引ける人」の制限を外すか、持ち物や自室でない場所に置く"));
        assert!(help[3].contains("「遅れる」"));
        assert!(help[3].contains("カード.md の「出る条件」を外す"));
        assert!(help[4].contains("「足りない」"));
        assert!(help[4].contains("カードの枚数・トークン・出る条件を見直す"));
        assert_eq!(model.removal_help(&[3, 4], "犯人").len(), 2);
        assert!(model.removal_help(&[], "犯人").is_empty());
    }

    #[test]
    fn misleading_deduction_can_stand() {
        let dir = broken(
            "misleading",
            "推理.md",
            "農薬の瓶は物置のものだ | ワインを用意したのは冴である |",
            "農薬の瓶は物置のものだ | ワインは厨房で開けられた |",
        );
        assert!(codes_of(&dir).0.contains(&"misleading-stands"));
    }

    #[test]
    fn a_card_that_must_be_opened_cannot_be_hidden() {
        let dir = broken(
            "must-open",
            "推理.md",
            "農薬の瓶は物置のものだ | ワインを用意したのは冴である |",
            "農薬の瓶は物置のものだ | グラスに冴の指紋がある |",
        );
        assert!(!codes_of(&dir).0.contains(&"misleading-stands"));
        let dir = broken("may-hide", "カード.md", "| 必ず公開 |", "|  |");
        fs::write(
            dir.join("推理.md"),
            fs::read_to_string(dir.join("推理.md")).unwrap().replace(
                "農薬の瓶は物置のものだ | ワインを用意したのは冴である |",
                "農薬の瓶は物置のものだ | グラスに冴の指紋がある |",
            ),
        )
        .unwrap();
        assert!(codes_of(&dir).0.contains(&"misleading-stands"));
    }

    #[test]
    fn unknown_fact_is_reported() {
        let dir = broken("unknown", "推理.md", "| グラスに冴の指紋がある |", "| グラスに冴の指紋が付いている |");
        assert_eq!(codes_of(&dir).0, vec!["unknown-fact"]);
    }

    #[test]
    fn goals_follow_the_hide_rule() {
        let dir = broken("hide", "ルール.md", "| カードを隠す | できる |", "| カードを隠す | できない |");
        let codes = codes_of(&dir).0;
        assert_eq!(codes.iter().filter(|code| **code == "goal-unachievable").count(), 3);
    }

    #[test]
    fn too_few_tokens_leave_cards() {
        let dir = broken("tokens", "ルール.md", "調査(2 トークン)→ 議論 10 分 → 密談", "調査(1 トークン)→ 議論 10 分 → 密談");
        assert!(codes_of(&dir).0.contains(&"card-may-remain"));
    }

    #[test]
    fn a_card_gated_past_the_last_investigation_is_unreachable() {
        let dir = broken("gate", "カード.md", "| 2 回目の調査から |", "| 3 回目の調査から |");
        assert!(codes_of(&dir).0.contains(&"card-unreachable"));
    }

    #[test]
    fn belongings_need_the_rule() {
        let dir = broken("belongings", "ルール.md", "| 人の持ち物を調べる | できる |", "| 人の持ち物を調べる | できない |");
        assert!(codes_of(&dir).0.contains(&"card-unreachable"));
    }

    #[test]
    fn whisper_phase_conflicts_with_the_rule() {
        let dir = broken("whisper", "ルール.md", "| 密談 | できる |", "| 密談 | できない |");
        let codes = codes_of(&dir).0;
        assert!(codes.contains(&"rules-conflict"));
        assert!(codes.contains(&"goal-unachievable"));
    }

    #[test]
    fn an_accomplice_can_block_the_vote() {
        let dir = broken("accomplice", "ルール.md", "| 共犯者 | なし |", "| 共犯者 | 早瀬透 |");
        assert!(codes_of(&dir).0.contains(&"vote-not-decisive"));
    }

    #[test]
    fn everyone_lying_needs_evidence_on_cards() {
        let dir = broken("liars", "ルール.md", "| 嘘をつける人 | 犯人だけ |", "| 嘘をつける人 | 全員 |");
        assert!(codes_of(&dir).0.contains(&"unsolvable-without-trust"));
    }

    #[test]
    fn a_protected_secret_can_block_the_solution() {
        let dir = broken(
            "kept",
            "目標.md",
            "「誠と冴は恋人どうしである」が公開されない",
            "「冴の手は温室で農薬のにおいがした」が公開されない",
        );
        assert!(codes_of(&dir).0.contains(&"unsolvable-if-kept"));
    }

    #[test]
    fn own_room_cannot_be_searched_under_the_rule() {
        let goal = "| 早瀬透 | 自分の出生を確かめる | 2 | カード「古い手紙」を手に入れる |";
        let wanted = "| 霧見誠 | 手紙を取り戻す | 2 | カード「温室への誘い」を手に入れる |";
        let closed = broken("own-room", "目標.md", goal, wanted);
        let cards = fs::read_to_string(closed.join("カード.md")).unwrap();
        assert!(cards.contains("| 霧見誠 以外 | 公開できない |"));
        fs::write(closed.join("カード.md"), cards.replace("| 霧見誠 以外 | 公開できない |", "|  | 公開できない |")).unwrap();
        assert!(codes_of(&closed).0.contains(&"goal-unachievable"));
        let rules = fs::read_to_string(closed.join("ルール.md")).unwrap();
        assert!(rules.contains("| 自分の部屋を調べる | できない |"));
        fs::write(closed.join("ルール.md"), rules.replace("| 自分の部屋を調べる | できない |", "| 自分の部屋を調べる | できる |")).unwrap();
        assert!(!codes_of(&closed).0.contains(&"goal-unachievable"));
    }

    #[test]
    fn an_unreadable_card_condition_is_reported() {
        let dir = broken("condition", "カード.md", "| 2 回目の調査から |", "| そのうち |");
        assert!(codes_of(&dir).0.contains(&"card-condition-unreadable"));
    }

    #[test]
    fn a_card_the_owner_cannot_draw_cannot_be_obtained() {
        let dir = broken(
            "obtain",
            "カード.md",
            "| カード「遺言書の下書き」の公開後 |  |  |",
            "| カード「遺言書の下書き」の公開後 | 早瀬透 以外 |  |",
        );
        assert!(codes_of(&dir).0.contains(&"goal-unachievable"));
    }

    fn bare(cards: usize, players: usize, phases: &[Phase], hide: bool) -> Model {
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
            phases: phases.to_vec(),
            hide,
            ..Default::default()
        }
    }

    fn subsets_of(items: &[usize], size: usize) -> Vec<Vec<usize>> {
        if size == 0 {
            return vec![Vec::new()];
        }
        let mut all = Vec::new();
        for (index, item) in items.iter().enumerate() {
            for mut rest in subsets_of(&items[index + 1..], size - 1) {
                rest.insert(0, *item);
                all.push(rest);
            }
        }
        all
    }

    fn expected_finals(model: &Model) -> HashSet<(Vec<usize>, Vec<usize>)> {
        let cards: Vec<usize> = (0..model.gives.len()).collect();
        let mut finals = HashSet::new();
        for left in subsets_of(&cards, model.remaining()) {
            let rest: Vec<usize> = cards.iter().filter(|card| !left.contains(card)).copied().collect();
            for size in 0..=model.hidden_limit() {
                for hidden in subsets_of(&rest, size) {
                    finals.insert((hidden, left.clone()));
                }
            }
        }
        finals
    }

    #[test]
    fn final_states_match_the_lemma() {
        use Phase::{Discuss, Investigate, Vote};
        let shapes: Vec<Vec<Phase>> = vec![
            vec![Investigate(1), Discuss, Vote],
            vec![Investigate(2), Discuss, Vote],
            vec![Investigate(1), Discuss, Investigate(1), Discuss, Vote],
            vec![Investigate(2), Discuss, Investigate(1), Discuss, Vote],
            vec![Investigate(1), Discuss, Investigate(2), Discuss, Vote],
        ];
        let mut compared = 0;
        for phases in &shapes {
            for players in 2..=4 {
                for cards in 1..=6 {
                    for hide in [true, false] {
                        let model = bare(cards, players, phases, hide);
                        let explored = explore::explore(cards, players, phases, hide, 5_000_000).unwrap();
                        assert_eq!(
                            explored.finals,
                            expected_finals(&model),
                            "cards={cards} players={players} hide={hide} phases={phases:?}"
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(compared, 180);
    }

    fn random_model(random: &mut Random) -> Model {
        use Phase::{Discuss, Investigate, Vote};
        let cards = 3 + random.below(4);
        let players = 3;
        let base = 5;
        let middle = 3;
        let mut model = bare(
            cards,
            players,
            &[Investigate(1), Discuss, Investigate(1 + random.below(2) as u32), Discuss, Vote],
            random.below(5) != 0,
        );
        model.facts = (0..base + middle + 1).map(|fact| format!("f{fact}")).collect();
        model.goal = base + middle;
        for card in 0..cards {
            model.gives[card].push(random.below(base));
            if random.below(3) == 0 {
                model.gives[card].push(random.below(base));
            }
        }
        for player in 1..players {
            for _ in 0..random.below(3) {
                model.known[player].push(random.below(base));
            }
        }
        let rules = 3 + random.below(4);
        for index in 0..rules {
            let conclusion = match index {
                0 => model.goal,
                _ => base + random.below(middle + 1),
            };
            let premises: Vec<usize> = (0..1 + random.below(3)).map(|_| random.below(base + middle)).collect();
            let defeaters = match index > 1 && random.below(3) == 0 {
                true => vec![random.below(base + middle)],
                false => Vec::new(),
            };
            model.rules.push(Rule {
                line: index,
                text: format!("r{index}"),
                premises,
                conclusion,
                defeaters,
            });
        }
        model
    }

    fn rich_model(random: &mut Random) -> Model {
        use Phase::{Investigate, Vote, Whisper};
        let mut model = random_model(random);
        if random.below(3) == 0 {
            model.phases = vec![Investigate(1 + random.below(2) as u32), Whisper, Investigate(1), Vote];
        }
        if random.below(3) == 0 {
            model.players.push("p3".to_string());
            model.known.push(Vec::new());
        }
        let players = model.players.len();
        let cards = model.gives.len();
        model.side = (0..players).map(|player| player == 1 && random.below(4) == 0).collect();
        for _ in 0..cards {
            let only = match random.below(4) {
                0 => Some((0..players).filter(|_| random.below(2) == 0).collect()),
                _ => None,
            };
            let kind = random.below(8);
            model.traits.push(Traits {
                prereq: match random.below(6) {
                    0 => Some(random.below(cards)),
                    _ => None,
                },
                gate: match random.below(5) {
                    0 => 2,
                    1 => 3,
                    _ => 0,
                },
                only,
                must_open: kind == 0,
                sealed: kind == 1,
                ..Default::default()
            });
        }
        model.settle(&Game::default(), &mut Vec::new());
        model
    }

    #[test]
    fn proofs_hold_in_every_play_of_rich_models() {
        let mut random = Random(0xD1B54A32D192ED03);
        let (mut proved, mut refuted, mut conservative, mut skipped) = (0, 0, 0, 0);
        for round in 0..60000 {
            let base = rich_model(&mut random);
            let Some(finals) = explore::outcomes(&base, 400_000) else {
                skipped += 1;
                continue;
            };
            let view = base.worst();
            let others = view.others();
            let budget = view.budget();
            let failing = finals.iter().any(|mask| base.derive(mask, &others)[base.goal].is_none());
            let claim = match view.prove(&others, budget, &[view.goal], &[]) {
                Search::Proved(derivations) => {
                    assert!(!failing, "round {round}: proved, but a play defeats it");
                    proved += 1;
                    view.robust_claim("goal", &others, &[view.goal], &[], &derivations)
                }
                Search::Refuted(removed) => {
                    match failing {
                        true => refuted += 1,
                        false => conservative += 1,
                    }
                    view.cut_claim("goal", &others, &[view.goal], &[], &removed)
                }
                Search::Limit => continue,
            };
            let certificate = json!({"model": view.certificate_model(), "claims": [claim]});
            verify::verify(&certificate).unwrap_or_else(|message| panic!("round {round}: {message}"));
            for rule in view.rules.iter().filter(|rule| !rule.defeaters.is_empty()) {
                let stands = finals.iter().any(|mask| {
                    let why = base.derive(mask, &others);
                    rule.premises.iter().all(|fact| why[*fact].is_some())
                        && rule.defeaters.iter().all(|fact| why[*fact].is_none())
                });
                if let Search::Proved(_) = view.prove(&others, budget, &rule.defeaters, &rule.premises) {
                    assert!(!stands, "round {round}: a misleading deduction stands in some play");
                }
            }
        }
        println!("proved {proved}, refuted {refuted}, conservative {conservative}, skipped {skipped}");
        assert!(proved > 200 && refuted > 200, "{proved} {refuted} {conservative} {skipped}");
    }

    #[test]
    fn search_agrees_with_full_exploration() {
        let mut random = Random(0x9E3779B97F4A7C15);
        let (mut refuted, mut proved) = (0, 0);
        for _ in 0..3000 {
            let model = random_model(&mut random);
            let others = model.others();
            let explored = explore::explore(model.gives.len(), model.players.len(), &model.phases, model.hide, 5_000_000).unwrap();
            let states: Vec<Vec<Option<Why>>> = explored
                .finals
                .iter()
                .map(|(hidden, left)| {
                    let removed: Vec<usize> = hidden.iter().chain(left).copied().collect();
                    model.derive(&model.mask(&removed), &others)
                })
                .collect();
            let mut targets: Vec<(Vec<usize>, Vec<usize>)> = vec![(vec![model.goal], Vec::new())];
            for rule in model.rules.iter().filter(|rule| !rule.defeaters.is_empty()) {
                targets.push((rule.defeaters.clone(), rule.premises.clone()));
            }
            for (wanted, keep) in targets {
                let violated = states.iter().any(|why| {
                    keep.iter().all(|fact| why[*fact].is_some()) && wanted.iter().all(|fact| why[*fact].is_none())
                });
                let search = model.search(&others, model.budget(), &wanted, &keep);
                let proof = model.prove(&others, model.budget(), &wanted, &keep);
                assert_eq!(
                    matches!(proof, Search::Refuted(_)),
                    violated,
                    "cut sets disagree: gives={:?}",
                    model.gives
                );
                match search {
                    Search::Refuted(_) => refuted += 1,
                    Search::Proved(_) => proved += 1,
                    Search::Limit => panic!("limit"),
                }
                let found = matches!(search, Search::Refuted(_));
                assert_eq!(found, violated, "facts={:?} gives={:?}", model.facts.len(), model.gives);
            }
        }
        assert!(refuted > 300 && proved > 300, "refuted={refuted} proved={proved}");
    }

    #[test]
    fn certificates_of_random_models_are_accepted() {
        let mut random = Random(0x2545F4914F6CDD1D);
        let mut claims = 0;
        for _ in 0..500 {
            let model = random_model(&mut random);
            let others = model.others();
            let certificate = match model.prove(&others, model.budget(), &[model.goal], &[]) {
                Search::Proved(derivations) => model.robust_claim("goal", &others, &[model.goal], &[], &derivations),
                Search::Refuted(removed) => model.cut_claim("goal", &others, &[model.goal], &[], &removed),
                Search::Limit => panic!("limit"),
            };
            let document = json!({"model": model.certificate_model(), "claims": [certificate]});
            verify::verify(&document).unwrap();
            claims += 1;
        }
        assert_eq!(claims, 500);
    }

    #[test]
    fn a_wrong_certificate_is_rejected() {
        let model = {
            let mut model = bare(2, 3, &[Phase::Investigate(1), Phase::Discuss, Phase::Vote], true);
            model.facts = vec!["goal".to_string(), "clue".to_string()];
            model.gives[0].push(1);
            model.rules.push(Rule { line: 0, text: "r".to_string(), premises: vec![1], conclusion: 0, defeaters: Vec::new() });
            model
        };
        let others = model.others();
        let why = model.derive(&[true, true], &others);
        let steps = model.steps(&why, model.goal);
        let claim = model.robust_claim("goal", &others, &[model.goal], &[], &[steps]);
        let document = json!({"model": model.certificate_model(), "claims": [claim]});
        assert!(verify::verify(&document).is_err());
    }

    fn random_actions(random: &mut Random, model: &mut Model) {
        let players = model.players.len();
        for index in 0..1 + random.below(3) {
            let mut actors: Vec<usize> = (0..players).filter(|_| random.below(2) == 0).collect();
            if actors.is_empty() {
                actors.push(random.below(players));
            }
            let target = match random.below(2) {
                0 => action::Target::Person(random.below(players)),
                _ => action::Target::Role { holder: random.below(players), fact: 0 },
            };
            let success = match random.below(3) {
                0 => crate::scenario::Success::Outpower,
                1 => crate::scenario::Success::PowerAtLeast(1 + random.below(6) as u32),
                _ => crate::scenario::Success::Outpower,
            };
            let spec = action::Spec { line: index, name: format!("a{index}"), actors, target, success };
            if !spec.contenders().is_empty() {
                model.actions.push(spec);
            }
        }
    }

    fn power_model(random: &mut Random, exact: bool) -> Model {
        use Phase::{Discuss, Investigate, Vote, Whisper};
        let mut model = match exact {
            false => rich_model(random),
            true => {
                let rounds = 1 + random.below(2);
                let players = 2 + random.below(3 - rounds);
                let power_cards = 1 + random.below(3);
                let junk = rounds * players;
                let mut phases = Vec::new();
                for _ in 0..rounds {
                    phases.push(Investigate(1));
                    phases.push(match random.below(3) {
                        0 => Whisper,
                        _ => Discuss,
                    });
                }
                phases.push(Vote);
                let mut model = bare(power_cards + junk, players, &phases, random.below(2) == 0);
                for _ in 0..power_cards {
                    model.traits.push(Traits {
                        gate: match rounds == 2 && random.below(3) == 0 {
                            true => 2,
                            false => 0,
                        },
                        ..Default::default()
                    });
                    model.card_power.push(1 + random.below(4) as u32);
                }
                model.traits.resize(power_cards + junk, Traits::default());
                model.card_power.resize(power_cards + junk, 0);
                model
            }
        };
        let players = model.players.len();
        if !exact {
            model.card_power = (0..model.gives.len())
                .map(|_| match random.below(3) {
                    0 => 1 + random.below(4) as u32,
                    _ => 0,
                })
                .collect();
        }
        model.power = (0..players).map(|_| random.below(4) as u32).collect();
        model.give = random.below(2) == 0;
        random_actions(random, &mut model);
        model
    }

    #[test]
    fn power_ranges_and_action_outcomes_hold_in_every_play() {
        use crate::scenario::Success;
        let mut random = Random(0x9E3779B97F4A7C15);
        let (mut exact, mut sound, mut skipped) = (0, 0, 0);
        let (mut both, mut only_success, mut only_failure, mut spread) = (0, 0, 0, 0);
        for round in 0..3000 {
            let is_exact = round % 2 == 0;
            let model = power_model(&mut random, is_exact);
            let Some(finals) = explore::powers(&model, 300_000) else {
                skipped += 1;
                continue;
            };
            let ranges = action::ranges(&model);
            for player in 0..model.players.len() {
                let lowest = finals.iter().map(|power| power[player]).min().unwrap();
                let highest = finals.iter().map(|power| power[player]).max().unwrap();
                let range = ranges[player];
                assert!(range.low <= lowest && highest <= range.high, "round {round}: p{player} {range:?} vs {lowest}..{highest}");
                if is_exact {
                    assert_eq!((range.low, range.high), (lowest, highest), "round {round}: p{player} is not exact");
                }
                spread += usize::from(range.low < range.high);
            }
            for spec in &model.actions {
                let judged = action::possible(spec, &ranges);
                let (mut can_succeed, mut can_fail) = (false, false);
                for power in &finals {
                    for actor in spec.contenders() {
                        let subject = power[spec.subject()];
                        let wins = match spec.success {
                            Success::Outpower => power[actor] > subject,
                            Success::PowerAtLeast(need) => power[actor] >= need,
                            Success::RightChoice => unreachable!(),
                        };
                        can_succeed |= wins;
                        can_fail |= !wins;
                    }
                }
                assert!(!can_succeed || judged.success, "round {round}: {} succeeds in a play judged impossible", spec.name);
                assert!(!can_fail || judged.failure, "round {round}: {} fails in a play judged impossible", spec.name);
                match is_exact {
                    true => {
                        assert_eq!(can_succeed, judged.success, "round {round}: {} success is not exact", spec.name);
                        assert_eq!(can_fail, judged.failure, "round {round}: {} failure is not exact", spec.name);
                        exact += 1;
                    }
                    false => sound += 1,
                }
                match (judged.success, judged.failure) {
                    (true, true) => both += 1,
                    (true, false) => only_success += 1,
                    (false, true) => only_failure += 1,
                    (false, false) => unreachable!(),
                }
            }
        }
        println!("exact {exact}, sound {sound}, skipped {skipped}, both {both}, success-only {only_success}, failure-only {only_failure}, spread {spread}");
        assert!(exact > 800 && sound > 800, "{exact} {sound} {skipped}");
        assert!(both > 300 && only_success > 50 && only_failure > 50, "{both} {only_success} {only_failure}");
        assert!(spread > 1000, "{spread}");
    }

    #[test]
    fn certificates_with_actions_are_accepted_and_tampering_is_rejected() {
        let mut random = Random(0xA24BAED4963EE407);
        let mut accepted = 0;
        for _ in 0..300 {
            let exact = random.below(2) == 0;
            let mut model = power_model(&mut random, exact);
            model.actions.retain(|spec| spec.role_fact().is_none());
            let game = Game {
                actions: model
                    .actions
                    .iter()
                    .map(|spec| crate::scenario::Action {
                        line: spec.line,
                        name: spec.name.clone(),
                        actors: Vec::new(),
                        target: crate::scenario::ActionTarget::Person(String::new()),
                        target_text: String::new(),
                        success: spec.success,
                        success_text: String::new(),
                    })
                    .collect(),
                ..Default::default()
            };
            let report = action::check(&game, &model);
            let claims: Vec<Value> = report.claims;
            let document = json!({"model": model.certificate_model(), "claims": claims});
            verify::verify(&document).unwrap();
            accepted += 1;
            if model.actions.is_empty() {
                continue;
            }
            let mut tampered = document.clone();
            let ranges = tampered["claims"][0]["ranges"].as_array_mut().unwrap();
            let high = ranges[0]["high"].as_u64().unwrap();
            ranges[0]["high"] = json!(high + 1);
            assert!(verify::verify(&tampered).is_err());
            let mut flipped = document.clone();
            let success = flipped["claims"][1]["success"].as_bool().unwrap();
            flipped["claims"][1]["success"] = json!(!success);
            assert!(verify::verify(&flipped).is_err());
        }
        assert_eq!(accepted, 300);
    }

    fn without(name: &str, file: &str) -> PathBuf {
        let dir = broken(name, "ルール.md", "投票", "投票");
        fs::remove_file(dir.join(file)).unwrap();
        dir
    }

    fn diagnostics_of(dir: &Path) -> Vec<Diagnostic> {
        let mut loader = Loader::new(dir);
        let world = loader.load_world().unwrap();
        let game = loader.load_game(&world.entities()).unwrap();
        let mut diagnostics = std::mem::take(&mut loader.diagnostics);
        if let Some(model) = build(&game, &world.persons, &mut diagnostics) {
            diagnostics.extend(check(&game, &model).diagnostics);
        }
        diagnostics
    }

    fn find(diagnostics: &[Diagnostic], code: &str) -> Diagnostic {
        diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == code)
            .unwrap_or_else(|| panic!("no {code} in {:?}", diagnostics.iter().map(|d| d.code).collect::<Vec<_>>()))
            .clone()
    }

    #[test]
    fn an_action_file_without_the_phase_conflicts() {
        let dir = broken("action-no-phase", "ルール.md", "投票 → アクション", "投票");
        let found = find(&diagnostics_of(&dir), "rules-conflict");
        assert_eq!(found.severity, Severity::Error);
        assert!(found.message.contains("進行に「アクション」がない"));
    }

    #[test]
    fn the_action_phase_without_a_file_conflicts() {
        let found = find(&diagnostics_of(&without("action-no-file", "アクション.md")), "rules-conflict");
        assert!(found.message.contains("アクション.md がない"));
    }

    #[test]
    fn the_action_phase_comes_once_after_the_vote() {
        let dir = broken("action-before-vote", "ルール.md", "議論 15 分 → 投票 → アクション", "議論 15 分 → アクション → 投票");
        let found = find(&diagnostics_of(&dir), "rules-unreadable");
        assert!(found.message.contains("アクション"));
    }

    #[test]
    fn an_unreadable_success_condition_lists_the_forms() {
        let dir = broken("action-unreadable", "アクション.md", "対象よりパワーが高い", "対象より強い");
        let found = find(&diagnostics_of(&dir), "action-unreadable");
        assert_eq!(found.severity, Severity::Error);
        assert!(found.help[0].contains("対象よりパワーが高い"));
        assert!(found.help[0].contains("パワーが N 以上"));
        assert!(found.help[0].contains("対象を正しく選ぶ"));
    }

    #[test]
    fn a_role_needs_exactly_one_secret() {
        let unknown = broken("action-role-none", "アクション.md", "| 全員 | 遺言の執行人 |", "| 全員 | 存在しない役 |");
        assert_eq!(find(&diagnostics_of(&unknown), "action-target-unknown").severity, Severity::Error);
        let twice = broken("action-role-twice", "秘密.md", "| 遺言の執行人は白石冴である | 白石冴 | 遺言書の下書き |", "| 遺言の執行人は白石冴である | 白石冴 | 遺言書の下書き |\n| 遺言の執行人は霧見誠である | 霧見誠 | |");
        assert!(find(&diagnostics_of(&twice), "action-target-unknown").message.contains("2 つ"));
    }

    #[test]
    fn a_choice_needs_a_role_to_choose() {
        let dir = broken("action-choice-person", "アクション.md", "| 全員 | 遺言の執行人 | 対象よりパワーが高い |", "| 全員 | 白石冴 | 対象を正しく選ぶ |");
        assert_eq!(find(&diagnostics_of(&dir), "action-unreadable").severity, Severity::Error);
    }

    #[test]
    fn an_action_decided_by_power_is_a_warning_with_the_numbers() {
        let strong = broken("action-strong-target", "登場人物.md", "| 白石冴 | 冴 | プレイヤー、犯人 | 宗一郎の秘書 | わたし | 冴の部屋 | 2 |", "| 白石冴 | 冴 | プレイヤー、犯人 | 宗一郎の秘書 | わたし | 冴の部屋 | 9 |");
        let found = find(&diagnostics_of(&strong), "action-decided");
        assert_eq!(found.severity, Severity::Warning);
        assert!(found.message.contains("成功しない"));
        assert!(found.notes[0].contains("多くても 4"));
        assert!(found.notes[0].contains("少なくても 9"));
        assert!(found.notes[1].contains("白石冴 9"));
        assert!(found.help[0].contains("パワー"));
        let weak = broken("action-weak-target", "登場人物.md", "| 白石冴 | 冴 | プレイヤー、犯人 | 宗一郎の秘書 | わたし | 冴の部屋 | 2 |", "| 白石冴 | 冴 | プレイヤー、犯人 | 宗一郎の秘書 | わたし | 冴の部屋 | 0 |");
        let weak = broken_from(&weak, "登場人物.md", "| 霧見誠 | 誠 | プレイヤー | 宗一郎の長男 | 私 | 誠の部屋 | 2 |", "| 霧見誠 | 誠 | プレイヤー | 宗一郎の長男 | 私 | 誠の部屋 | 9 |");
        let weak = broken_from(&weak, "登場人物.md", "| 早瀬透 | 透 | プレイヤー | 住み込みの庭師 | 俺 | 使用人室 | 1 |", "| 早瀬透 | 透 | プレイヤー | 住み込みの庭師 | 俺 | 使用人室 | 9 |");
        let diagnostics = diagnostics_of(&weak);
        assert!(find(&diagnostics, "action-decided").message.contains("失敗しない"));
        assert!(diagnostics.iter().any(|diagnostic| diagnostic.code == "goal-unachievable"));
    }

    fn broken_from(dir: &Path, file: &str, old: &str, new: &str) -> PathBuf {
        let text = fs::read_to_string(dir.join(file)).unwrap();
        assert!(text.contains(old), "{old} is not in {file}");
        fs::write(dir.join(file), text.replace(old, new)).unwrap();
        dir.to_path_buf()
    }

    #[test]
    fn a_role_everyone_knows_is_a_warning() {
        let dir = broken("action-role-known", "秘密.md", "| 遺言の執行人は白石冴である | 白石冴 |", "| 遺言の執行人は白石冴である | 霧見誠、早瀬透、白石冴 |");
        assert_eq!(find(&diagnostics_of(&dir), "action-target-known").severity, Severity::Warning);
    }

    #[test]
    fn a_role_that_cannot_be_derived_is_an_error() {
        let dir = broken("action-role-hidden", "秘密.md", "| 白石冴 | 遺言書の下書き |", "| 白石冴 | |");
        let found = find(&diagnostics_of(&dir), "action-target-unreachable");
        assert_eq!(found.severity, Severity::Error);
        assert!(found.notes[0].contains("遺言の執行人は白石冴である"));
    }

    #[test]
    fn action_goals_follow_the_possible_outcomes() {
        let wrongly_declared = broken("action-goal-declared", "目標.md", "アクション「遺言書の確保」が成功しない |", "アクション「遺言書の確保」が成功しない(達成できない目標) |");
        assert!(diagnostics_of(&wrongly_declared).iter().any(|diagnostic| diagnostic.code == "goal-achievable"));
        let unknown = broken("action-goal-unknown", "目標.md", "アクション「遺言書の確保」が成功する |", "アクション「存在しない」が成功する |");
        assert_eq!(find(&diagnostics_of(&unknown), "unknown-action").severity, Severity::Error);
    }

    #[test]
    fn unreadable_power_cells_are_reported() {
        let person = broken("power-person", "登場人物.md", "| 霧見誠 | 誠 | プレイヤー | 宗一郎の長男 | 私 | 誠の部屋 | 2 |", "| 霧見誠 | 誠 | プレイヤー | 宗一郎の長男 | 私 | 誠の部屋 | 強い |");
        assert!(diagnostics_of(&person).iter().any(|diagnostic| diagnostic.code == "table-row" && diagnostic.message.contains("パワー")));
        let card = broken("power-card", "カード.md", "| +2 |", "| 2 つ |");
        let found = find(&diagnostics_of(&card), "card-condition-unreadable");
        assert!(found.help[0].contains("+2"));
    }

    #[test]
    fn the_sample_certificate_verifies_the_role_derivation() {
        let dir = sample();
        let mut loader = Loader::new(&dir);
        let world = loader.load_world().unwrap();
        let game = loader.load_game(&world.entities()).unwrap();
        let mut diagnostics = Vec::new();
        let model = build(&game, &world.persons, &mut diagnostics).unwrap();
        let certificate = check(&game, &model).certificate.unwrap();
        let lines = verify::verify(&certificate).unwrap();
        assert!(lines.iter().any(|line| line.contains("パワーの範囲")));
        assert!(lines.iter().any(|line| line.contains("対象の役はすべてのカードが公開されれば推理で届く")));
        let mut forged = certificate.clone();
        let claim = forged["claims"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|claim| claim["claim"] == "action")
            .unwrap();
        claim["derivation"] = json!([]);
        assert!(verify::verify(&forged).is_err());
        let mut lowered = certificate.clone();
        let ranges = lowered["claims"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|claim| claim["claim"] == "power")
            .unwrap()["ranges"]
            .as_array_mut()
            .unwrap();
        ranges[2]["high"] = json!(2);
        assert!(verify::verify(&lowered).is_err());
    }
}
