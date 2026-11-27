#[cfg(test)]
use crate::play::Model;
use crate::scenario::Phase;
use std::collections::{HashSet, VecDeque};

const FIELD: u8 = 0;
const HIDDEN: u8 = 1;
const OPEN: u8 = 2;

#[derive(Clone, PartialEq, Eq, Hash)]
struct State {
    phase: usize,
    hider_tokens: u32,
    other_tokens: u32,
    cards: Vec<u8>,
}

pub struct Explored {
    pub states: usize,
    pub finals: HashSet<(Vec<usize>, Vec<usize>)>,
}

fn enter(phase: usize, phases: &[Phase], players: usize, cards: Vec<u8>) -> State {
    let tokens = match phases.get(phase) {
        Some(Phase::Investigate(tokens)) => *tokens,
        _ => 0,
    };
    State {
        phase,
        hider_tokens: tokens,
        other_tokens: tokens * (players as u32 - 1),
        cards,
    }
}

fn successors(state: &State, phases: &[Phase], players: usize, hide: bool) -> Vec<State> {
    let mut next = Vec::new();
    match phases[state.phase] {
        Phase::Investigate(_) => {
            for card in (0..state.cards.len()).filter(|card| state.cards[*card] == FIELD) {
                if state.hider_tokens > 0 {
                    let mut drawn = state.clone();
                    drawn.hider_tokens -= 1;
                    drawn.cards[card] = OPEN;
                    next.push(drawn.clone());
                    if hide {
                        drawn.cards[card] = HIDDEN;
                        next.push(drawn);
                    }
                }
                if state.other_tokens > 0 {
                    let mut drawn = state.clone();
                    drawn.other_tokens -= 1;
                    drawn.cards[card] = OPEN;
                    next.push(drawn);
                }
            }
            if next.is_empty() {
                next.push(enter(state.phase + 1, phases, players, state.cards.clone()));
            }
        }
        Phase::Discuss => {
            for card in (0..state.cards.len()).filter(|card| state.cards[*card] == HIDDEN) {
                let mut published = state.clone();
                published.cards[card] = OPEN;
                next.push(published);
            }
            next.push(enter(state.phase + 1, phases, players, state.cards.clone()));
        }
        Phase::Whisper => next.push(enter(state.phase + 1, phases, players, state.cards.clone())),
        Phase::Vote => {}
    }
    next
}

pub fn explore(cards: usize, players: usize, phases: &[Phase], hide: bool, limit: usize) -> Option<Explored> {
    let start = enter(0, phases, players, vec![FIELD; cards]);
    let mut seen: HashSet<State> = HashSet::from([start.clone()]);
    let mut queue = VecDeque::from([start]);
    let mut finals = HashSet::new();
    while let Some(state) = queue.pop_front() {
        if phases[state.phase] == Phase::Vote {
            let pick = |kind: u8| -> Vec<usize> {
                (0..cards).filter(|card| state.cards[*card] == kind).collect()
            };
            finals.insert((pick(HIDDEN), pick(FIELD)));
            continue;
        }
        for next in successors(&state, phases, players, hide) {
            let grows = (0..cards).all(|card| state.cards[card] != OPEN || next.cards[card] == OPEN);
            assert!(grows, "a public card became hidden");
            if seen.insert(next.clone()) {
                queue.push_back(next);
            }
        }
        if seen.len() > limit {
            return None;
        }
    }
    Some(Explored {
        states: seen.len(),
        finals,
    })
}

#[cfg(test)]
const HELD: u8 = 3;

#[cfg(test)]
type Position = (usize, Vec<u8>, Vec<u8>);

#[cfg(test)]
pub type Play = (Vec<bool>, Vec<u32>);

#[cfg(test)]
fn drawn(track: bool, holder: usize, published: bool) -> u8 {
    match (track, published) {
        (false, true) => OPEN,
        (false, false) => HELD + holder as u8,
        (true, _) => HELD + 2 * holder as u8 + published as u8,
    }
}

#[cfg(test)]
fn is_published(track: bool, code: u8) -> bool {
    match track {
        false => code == OPEN,
        true => code >= HELD && (code - HELD) % 2 == 1,
    }
}

#[cfg(test)]
fn holder_of(track: bool, code: u8) -> Option<usize> {
    match (track, code) {
        (_, FIELD | OPEN) => None,
        (false, code) => Some((code - HELD) as usize),
        (true, code) => Some(((code - HELD) / 2) as usize),
    }
}

#[cfg(test)]
fn begin(model: &Model, phase: usize, cards: Vec<u8>) -> Position {
    let tokens = match model.phases.get(phase) {
        Some(Phase::Investigate(tokens)) => *tokens as u8,
        _ => 0,
    };
    (phase, vec![tokens; model.players.len()], cards)
}

#[cfg(test)]
fn draws(model: &Model, position: &Position, track: bool) -> Vec<Position> {
    let (phase, tokens, state) = position;
    let round = model.phases[..=*phase]
        .iter()
        .filter(|phase| matches!(phase, Phase::Investigate(_)))
        .count();
    let mut next = Vec::new();
    for player in (0..model.players.len()).filter(|player| tokens[*player] > 0) {
        for card in 0..state.len() {
            let traits = model.traits(card);
            let waiting = traits.gate > round || traits.prereq.is_some_and(|link| !is_published(track, state[link]));
            if state[card] != FIELD || waiting || !model.can_draw(player, card) {
                continue;
            }
            let mut spent = tokens.clone();
            spent[player] -= 1;
            let published: Vec<bool> = match (traits.must_open, traits.sealed, model.on_side(player) && model.hide) {
                (true, _, _) => vec![true],
                (false, true, _) => vec![false],
                (false, false, true) => vec![true, false],
                (false, false, false) => vec![true],
            };
            for published in published {
                let mut cards = state.clone();
                cards[card] = drawn(track, player, published);
                next.push((*phase, spent.clone(), cards));
            }
        }
    }
    next
}

#[cfg(test)]
fn handed(model: &Model, position: &Position) -> Vec<Position> {
    let (phase, tokens, state) = position;
    let mut next = Vec::new();
    for card in (0..state.len()).filter(|card| state[*card] >= HELD) {
        let published = is_published(true, state[card]);
        let holder = holder_of(true, state[card]).unwrap_or(0);
        for receiver in (0..model.players.len()).filter(|receiver| *receiver != holder) {
            let mut cards = state.clone();
            cards[card] = drawn(true, receiver, published);
            next.push((*phase, tokens.clone(), cards));
        }
    }
    next
}

#[cfg(test)]
fn plays(model: &Model, limit: usize, track: bool) -> Option<HashSet<Play>> {
    let start = begin(model, 0, vec![FIELD; model.gives.len()]);
    let mut seen: HashSet<Position> = HashSet::from([start.clone()]);
    let mut queue = VecDeque::from([start]);
    let mut finals = HashSet::new();
    while let Some(position) = queue.pop_front() {
        let (phase, tokens, state) = &position;
        let mut next = Vec::new();
        match model.phases[*phase] {
            Phase::Vote => {
                let visible = state
                    .iter()
                    .map(|code| {
                        is_published(track, *code)
                            || (*code >= HELD && holder_of(track, *code).is_some_and(|holder| !model.on_side(holder)))
                    })
                    .collect();
                let power = match track {
                    false => Vec::new(),
                    true => (0..model.players.len())
                        .map(|player| {
                            let base = model.power.get(player).copied().unwrap_or(0);
                            let cards: u32 = (0..state.len())
                                .filter(|card| holder_of(true, state[*card]) == Some(player))
                                .map(|card| model.card_power.get(card).copied().unwrap_or(0))
                                .sum();
                            base + cards
                        })
                        .collect(),
                };
                finals.insert((visible, power));
                continue;
            }
            Phase::Investigate(_) => {
                next = draws(model, &position, track);
                if next.is_empty() {
                    next.push(begin(model, phase + 1, state.clone()));
                }
            }
            Phase::Discuss => {
                let hidden = |card: &usize| state[*card] >= HELD && !is_published(track, state[*card]);
                for card in (0..state.len()).filter(hidden).filter(|card| !model.traits(*card).sealed) {
                    let mut cards = state.clone();
                    cards[card] = match track {
                        false => OPEN,
                        true => state[card] | 1,
                    };
                    next.push((*phase, tokens.clone(), cards));
                }
                if track && model.give {
                    next.extend(handed(model, &position));
                }
                next.push(begin(model, phase + 1, state.clone()));
            }
            Phase::Whisper => {
                if track && model.give {
                    next.extend(handed(model, &position));
                }
                next.push(begin(model, phase + 1, state.clone()));
            }
        }
        for item in next {
            if seen.insert(item.clone()) {
                queue.push_back(item);
            }
        }
        if seen.len() > limit {
            return None;
        }
    }
    Some(finals)
}

#[cfg(test)]
pub fn outcomes(model: &Model, limit: usize) -> Option<HashSet<Vec<bool>>> {
    plays(model, limit, false).map(|finals| finals.into_iter().map(|(visible, _)| visible).collect())
}

#[cfg(test)]
pub fn powers(model: &Model, limit: usize) -> Option<HashSet<Vec<u32>>> {
    plays(model, limit, true).map(|finals| finals.into_iter().map(|(_, power)| power).collect())
}
