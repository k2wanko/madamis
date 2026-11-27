use serde_json::Value;
use std::collections::{HashMap, HashSet};

const BRUTE_FORCE_LIMIT: usize = 2_000_000;

struct Rule<'a> {
    premises: Vec<&'a str>,
    conclusion: &'a str,
    misleading: bool,
}

struct Card<'a> {
    name: &'a str,
    gives: Vec<&'a str>,
    after: Option<&'a str>,
    gone: bool,
    free: bool,
    fixed: bool,
    round: u64,
    only: Option<Vec<&'a str>>,
    power: u32,
}

enum Success {
    Outpower,
    AtLeast(u32),
    Choice,
}

struct Action<'a> {
    name: &'a str,
    actors: Vec<&'a str>,
    subject: &'a str,
    role: Option<&'a str>,
    success: Success,
}

struct Checker<'a> {
    cards: Vec<Card<'a>>,
    known: HashMap<&'a str, Vec<&'a str>>,
    rules: Vec<Rule<'a>>,
    goal: &'a str,
    budget: usize,
    remaining: usize,
    players: Vec<&'a str>,
    powers: HashMap<&'a str, u32>,
    rounds: Vec<usize>,
    give: bool,
    actions: Vec<Action<'a>>,
}

fn text<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value[key].as_str().ok_or_else(|| format!("`{key}` is missing"))
}

fn texts<'a>(value: &'a Value, key: &str) -> Result<Vec<&'a str>, String> {
    value[key]
        .as_array()
        .ok_or_else(|| format!("`{key}` is missing"))?
        .iter()
        .map(|item| item.as_str().ok_or_else(|| format!("`{key}` has a non-string item")))
        .collect()
}

fn items<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value[key].as_array().ok_or_else(|| format!("`{key}` is missing"))
}

fn hittable(family: &[&Vec<&str>], budget: usize, spare: usize, fixed: &dyn Fn(&str) -> bool) -> bool {
    let Some(first) = family.first() else { return true };
    if budget == 0 {
        return false;
    }
    first.iter().any(|card| {
        let costly = fixed(card);
        if costly && spare == 0 {
            return false;
        }
        let rest: Vec<&Vec<&str>> = family.iter().filter(|set| !set.contains(card)).copied().collect();
        hittable(&rest, budget - 1, spare - costly as usize, fixed)
    })
}

fn disjoint_count(family: &[&Vec<&str>]) -> usize {
    let mut used: HashSet<&str> = HashSet::new();
    let mut count = 0;
    for set in family {
        if set.iter().all(|card| !used.contains(card)) {
            used.extend(set.iter().copied());
            count += 1;
        }
    }
    count
}

fn subsets(size: usize, limit: usize, visit: &mut dyn FnMut(&[usize]) -> Result<(), String>) -> Result<(), String> {
    fn extend(
        chosen: &mut Vec<usize>,
        from: usize,
        size: usize,
        limit: usize,
        visit: &mut dyn FnMut(&[usize]) -> Result<(), String>,
    ) -> Result<(), String> {
        visit(chosen)?;
        if chosen.len() == limit {
            return Ok(());
        }
        for next in from..size {
            chosen.push(next);
            extend(chosen, next + 1, size, limit, visit)?;
            chosen.pop();
        }
        Ok(())
    }
    extend(&mut Vec::new(), 0, size, limit, visit)
}

impl<'a> Checker<'a> {
    fn new(model: &'a Value) -> Result<Self, String> {
        let mut cards = Vec::new();
        for card in items(model, "cards")? {
            cards.push(Card {
                name: text(card, "name")?,
                gives: texts(card, "gives")?,
                after: card["after"].as_str(),
                gone: card["gone"].as_bool().unwrap_or(false),
                free: card["free"].as_bool().unwrap_or(false),
                fixed: card["fixed"].as_bool().unwrap_or(false),
                round: card["round"].as_u64().unwrap_or(1),
                only: match card["only"].is_array() {
                    true => Some(texts(card, "only")?),
                    false => None,
                },
                power: card["power"].as_u64().unwrap_or(0) as u32,
            });
        }
        let mut known = HashMap::new();
        for entry in items(model, "known")? {
            known.insert(text(entry, "player")?, texts(entry, "facts")?);
        }
        let mut rules = Vec::new();
        for rule in items(model, "rules")? {
            rules.push(Rule {
                premises: texts(rule, "premises")?,
                conclusion: text(rule, "conclusion")?,
                misleading: !texts(rule, "defeaters")?.is_empty(),
            });
        }
        let mut powers = HashMap::new();
        for entry in model["powers"].as_array().into_iter().flatten() {
            powers.insert(text(entry, "player")?, entry["power"].as_u64().unwrap_or(0) as u32);
        }
        let mut actions = Vec::new();
        for action in model["actions"].as_array().into_iter().flatten() {
            let target = &action["target"];
            let (subject, role) = match target["person"].as_str() {
                Some(person) => (person, None),
                None => (text(target, "holder")?, Some(text(target, "role")?)),
            };
            let success = match text(&action["success"], "kind")? {
                "outpower" => Success::Outpower,
                "at-least" => Success::AtLeast(action["success"]["value"].as_u64().ok_or("`value` is missing")? as u32),
                "choice" => Success::Choice,
                other => return Err(format!("unknown success kind `{other}`")),
            };
            actions.push(Action {
                name: text(action, "name")?,
                actors: texts(action, "actors")?,
                subject,
                role,
                success,
            });
        }
        Ok(Self {
            cards,
            known,
            rules,
            goal: text(model, "goal")?,
            budget: model["budget"].as_u64().ok_or("`budget` is missing")? as usize,
            remaining: model["remaining"].as_u64().unwrap_or(0) as usize,
            players: texts(model, "players").unwrap_or_default(),
            powers,
            rounds: model["rounds"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|tokens| tokens.as_u64().map(|tokens| tokens as usize))
                .collect(),
            give: model["give"].as_bool().unwrap_or(false),
            actions,
        })
    }

    fn card(&self, name: &str) -> Option<&Card<'a>> {
        self.cards.iter().find(|card| card.name == name)
    }

    fn chain(&self, name: &'a str) -> Vec<&'a str> {
        let mut chain = vec![name];
        let mut current = name;
        while let Some(next) = self.card(current).and_then(|card| card.after) {
            if chain.contains(&next) {
                break;
            }
            chain.push(next);
            current = next;
        }
        chain
    }

    fn shown(&self, name: &'a str, visible: &dyn Fn(&str) -> bool) -> bool {
        self.chain(name)
            .iter()
            .all(|link| visible(link) && self.card(link).is_some_and(|card| !card.gone))
    }

    fn fixed(&self, name: &str) -> bool {
        self.card(name).is_none_or(|card| card.fixed)
    }

    fn free(&self, name: &'a str) -> bool {
        self.chain(name)
            .iter()
            .any(|link| self.card(link).is_none_or(|card| card.gone))
            || self.card(name).is_some_and(|card| card.free)
    }

    fn within(&self, removed: &[&'a str], budget: usize) -> bool {
        let costly: Vec<&&str> = removed.iter().filter(|card| !self.free(card)).collect();
        costly.len() <= budget && costly.iter().filter(|card| self.fixed(card)).count() <= self.remaining
    }

    fn closure(&self, visible: &dyn Fn(&str) -> bool, group: &[&str]) -> HashSet<&'a str> {
        let mut facts: HashSet<&str> = HashSet::new();
        for player in group {
            facts.extend(self.known.get(player).into_iter().flatten().copied());
        }
        for card in &self.cards {
            if self.shown(card.name, visible) {
                facts.extend(card.gives.iter().copied());
            }
        }
        loop {
            let before = facts.len();
            for rule in self.rules.iter().filter(|rule| !rule.misleading) {
                if rule.premises.iter().all(|premise| facts.contains(premise)) {
                    facts.insert(rule.conclusion);
                }
            }
            if facts.len() == before {
                return facts;
            }
        }
    }

    fn derivation(
        &self,
        steps: &'a Value,
        group: &[&str],
        usable: &dyn Fn(&str) -> bool,
    ) -> Result<(HashSet<&'a str>, Vec<&'a str>), String> {
        let mut facts: HashSet<&str> = HashSet::new();
        let mut used: Vec<&str> = Vec::new();
        for step in steps.as_array().ok_or("a derivation is not a list")? {
            let fact = text(step, "fact")?;
            match text(step, "by")? {
                "card" => {
                    let card = text(step, "card")?;
                    let gives = &self
                        .card(card)
                        .ok_or_else(|| format!("card `{card}` does not exist"))?
                        .gives;
                    if !gives.contains(&fact) {
                        return Err(format!("card `{card}` does not give `{fact}`"));
                    }
                    if !self.shown(card, usable) {
                        return Err(format!("card `{card}` is not visible in this claim"));
                    }
                    for link in self.chain(card) {
                        if !used.contains(&link) {
                            used.push(link);
                        }
                    }
                }
                "known" => {
                    let player = text(step, "player")?;
                    let knows = self.known.get(player).is_some_and(|facts| facts.contains(&fact));
                    if !group.contains(&player) || !knows {
                        return Err(format!("`{player}` cannot contribute `{fact}`"));
                    }
                }
                "rule" => {
                    let index = step["rule"].as_u64().ok_or("`rule` is missing")? as usize;
                    let rule = self.rules.get(index).ok_or("rule index out of range")?;
                    if rule.misleading || rule.conclusion != fact {
                        return Err(format!("rule {index} does not conclude `{fact}`"));
                    }
                    if let Some(premise) = rule.premises.iter().find(|premise| !facts.contains(*premise)) {
                        return Err(format!("premise `{premise}` of rule {index} is not established"));
                    }
                }
                other => return Err(format!("unknown step kind `{other}`")),
            }
            facts.insert(fact);
        }
        Ok((facts, used))
    }

    fn cone(&self, targets: &[&'a str]) -> HashSet<&'a str> {
        let mut cone: HashSet<&str> = targets.iter().copied().collect();
        let mut stack: Vec<&str> = targets.to_vec();
        while let Some(fact) = stack.pop() {
            for rule in self.rules.iter().filter(|rule| !rule.misleading && rule.conclusion == fact) {
                for premise in &rule.premises {
                    if cone.insert(premise) {
                        stack.push(premise);
                    }
                }
            }
        }
        cone
    }

    fn brute_force(&self, group: &[&str], targets: &[&'a str], keep: &[&'a str], budget: usize) -> Result<(), String> {
        let mut wanted = targets.to_vec();
        wanted.extend(keep);
        let cone = self.cone(&wanted);
        let mut relevant: Vec<&str> = self
            .cards
            .iter()
            .filter(|card| card.gives.iter().any(|fact| cone.contains(fact)))
            .flat_map(|card| self.chain(card.name))
            .collect();
        relevant.sort_unstable();
        relevant.dedup();
        let (loose, costly): (Vec<&str>, Vec<&str>) = relevant.into_iter().partition(|card| self.free(card));
        if loose.len() > 20 {
            return Err("too many card sets to check by brute force".to_string());
        }
        let masks: Vec<u32> = match keep.is_empty() {
            true => vec![(1u32 << loose.len()) - 1],
            false => (0..1u32 << loose.len()).collect(),
        };
        let mut visited = 0;
        subsets(costly.len(), budget, &mut |chosen| {
            let picked: Vec<&str> = chosen.iter().map(|index| costly[*index]).collect();
            if !self.within(&picked, budget) {
                return Ok(());
            }
            for mask in &masks {
                visited += 1;
                if visited > BRUTE_FORCE_LIMIT {
                    return Err("too many card sets to check by brute force".to_string());
                }
                let mut removed = picked.clone();
                removed.extend(loose.iter().enumerate().filter(|(bit, _)| mask >> bit & 1 == 1).map(|(_, card)| *card));
                let facts = self.closure(&|card| !removed.contains(&card), group);
                let kept = keep.iter().all(|fact| facts.contains(fact));
                let reached = targets.iter().any(|fact| facts.contains(fact));
                if kept && !reached {
                    return Err(format!("removing {removed:?} defeats the claim"));
                }
            }
            Ok(())
        })
    }

    fn robust(&self, claim: &'a Value) -> Result<String, String> {
        let group = texts(claim, "group")?;
        let targets = texts(claim, "targets")?;
        let budget = claim["budget"].as_u64().ok_or("`budget` is missing")? as usize;
        if budget < self.budget {
            return Err("the claim uses a smaller budget than the model".to_string());
        }
        let mut supports = Vec::new();
        for steps in items(claim, "derivations")? {
            let (facts, used) = self.derivation(steps, &group, &|_| true)?;
            if !targets.iter().any(|target| facts.contains(target)) {
                return Err("a derivation does not reach any target".to_string());
            }
            supports.push(used);
        }
        if supports.is_empty() {
            return Err("no derivation is given".to_string());
        }
        if supports.iter().any(|set| set.is_empty()) {
            return Ok("カードを使わない導出があるので、何枚除いても残る".to_string());
        }
        supports.retain(|set| !set.iter().any(|card| self.free(card)));
        if self.remaining == 0 {
            for set in &mut supports {
                set.retain(|card| !self.fixed(card));
            }
        }
        let family: Vec<&Vec<&str>> = supports.iter().collect();
        if family.iter().any(|set| set.is_empty()) {
            return Ok("犯人側が隠せないカードだけを使う導出があるので、必ず残る".to_string());
        }
        if disjoint_count(&family) > budget {
            return Ok(format!(
                "カードを共有しない導出が {} 本あるので、{budget} 枚ではすべてを断てない",
                disjoint_count(&family)
            ));
        }
        if !hittable(&family, budget, self.remaining, &|card| self.fixed(card)) {
            return Ok(format!(
                "導出 {} 本のどれかは、どの {budget} 枚を除いても残る",
                supports.len()
            ));
        }
        let keep = match claim.get("keep_facts") {
            Some(_) => texts(claim, "keep_facts")?,
            None => Vec::new(),
        };
        self.brute_force(&group, &targets, &keep, budget)?;
        Ok(format!("{budget} 枚以下の除き方をすべて調べた"))
    }

    fn cut(&self, claim: &'a Value) -> Result<String, String> {
        let group = texts(claim, "group")?;
        let targets = texts(claim, "targets")?;
        let removed = texts(claim, "removed")?;
        if !self.within(&removed, self.budget) {
            return Err("more cards are removed than the budget allows".to_string());
        }
        let closed: HashSet<&str> = texts(claim, "closed")?.into_iter().collect();
        for player in &group {
            if let Some(fact) = self.known.get(player).into_iter().flatten().find(|fact| !closed.contains(*fact)) {
                return Err(format!("`{fact}` known by `{player}` is missing from the closed set"));
            }
        }
        for card in self.cards.iter().filter(|card| self.shown(card.name, &|name| !removed.contains(&name))) {
            if let Some(fact) = card.gives.iter().find(|fact| !closed.contains(*fact)) {
                return Err(format!("`{fact}` given by `{}` is missing from the closed set", card.name));
            }
        }
        for rule in self.rules.iter().filter(|rule| !rule.misleading) {
            if rule.premises.iter().all(|premise| closed.contains(premise)) && !closed.contains(rule.conclusion) {
                return Err(format!("the closed set is not closed under the rule for `{}`", rule.conclusion));
            }
        }
        if let Some(target) = targets.iter().find(|target| closed.contains(*target)) {
            return Err(format!("target `{target}` is in the closed set"));
        }
        for steps in items(claim, "keep")? {
            self.derivation(steps, &group, &|card| !removed.contains(&card))?;
        }
        Ok(format!("{} 枚を除くと、目的の事実を含まない閉じた集合がある", removed.len()))
    }

    fn drawable(&self, card: &Card<'a>, player: &str) -> bool {
        match self.give {
            true => self.players.iter().any(|other| card.only.as_ref().is_none_or(|only| only.contains(other))),
            false => card.only.as_ref().is_none_or(|only| only.contains(&player)),
        }
    }

    fn gain(&self, player: &str) -> u32 {
        let mut candidates: Vec<&Card> = self
            .cards
            .iter()
            .filter(|card| card.power > 0 && self.shown(card.name, &|_| true) && self.drawable(card, player))
            .collect();
        candidates.sort_by(|left, right| right.power.cmp(&left.power));
        let share = if self.give { self.players.len() } else { 1 };
        let slots: Vec<u64> = self
            .rounds
            .iter()
            .enumerate()
            .flat_map(|(index, tokens)| vec![index as u64 + 1; tokens * share])
            .collect();
        fn augment(card: usize, candidates: &[&Card], slots: &[u64], taken: &mut [Option<usize>], seen: &mut [bool]) -> bool {
            for slot in 0..slots.len() {
                if seen[slot] || slots[slot] < candidates[card].round {
                    continue;
                }
                seen[slot] = true;
                if taken[slot].is_none_or(|other| augment(other, candidates, slots, taken, seen)) {
                    taken[slot] = Some(card);
                    return true;
                }
            }
            false
        }
        let mut taken: Vec<Option<usize>> = vec![None; slots.len()];
        let mut total = 0;
        for index in 0..candidates.len() {
            let mut seen = vec![false; slots.len()];
            if augment(index, &candidates, &slots, &mut taken, &mut seen) {
                total += candidates[index].power;
            }
        }
        total
    }

    fn range(&self, player: &str) -> (u32, u32) {
        let low = self.powers.get(player).copied().unwrap_or(0);
        (low, low + self.gain(player))
    }

    fn power(&self, claim: &'a Value) -> Result<String, String> {
        let listed = items(claim, "ranges")?;
        if listed.len() != self.players.len() {
            return Err("the ranges do not list every player once".to_string());
        }
        for (entry, player) in listed.iter().zip(&self.players) {
            if text(entry, "player")? != *player {
                return Err("the ranges are not in the order of the players".to_string());
            }
            let claimed = (entry["low"].as_u64(), entry["high"].as_u64());
            let (low, high) = self.range(player);
            if claimed != (Some(low as u64), Some(high as u64)) {
                return Err(format!("`{player}` has the power range {low}..{high}, not {claimed:?}"));
            }
        }
        Ok(format!("{} 人のパワーの範囲を、トークンへのカードの割り当てから計算し直した", listed.len()))
    }

    fn action(&self, claim: &'a Value) -> Result<String, String> {
        let name = text(claim, "action")?;
        let action = self
            .actions
            .iter()
            .find(|action| action.name == name)
            .ok_or_else(|| format!("action `{name}` is not in the model"))?;
        let contenders: Vec<&str> = action.actors.iter().copied().filter(|actor| *actor != action.subject).collect();
        let (subject_low, subject_high) = self.range(action.subject);
        let ranges: Vec<(u32, u32)> = contenders.iter().map(|actor| self.range(actor)).collect();
        let (success, failure) = match action.success {
            Success::Outpower => (
                ranges.iter().any(|(_, high)| *high > subject_low),
                ranges.iter().any(|(low, _)| *low <= subject_high),
            ),
            Success::AtLeast(need) => (
                ranges.iter().any(|(_, high)| *high >= need),
                ranges.iter().any(|(low, _)| *low < need),
            ),
            Success::Choice => (true, true),
        };
        if claim["success"].as_bool() != Some(success) || claim["failure"].as_bool() != Some(failure) {
            return Err(format!("action `{name}` can succeed: {success}, can fail: {failure}"));
        }
        let mut detail = format!("成功しうる: {success}、失敗しうる: {failure}");
        if let (Some(role), true) = (action.role, !matches!(action.success, Success::AtLeast(_))) {
            let mut group = texts(claim, "group")?;
            let mut expected = contenders.clone();
            group.sort_unstable();
            expected.sort_unstable();
            if group != expected {
                return Err("the group is not the people who can act".to_string());
            }
            let (facts, _) = self.derivation(&claim["derivation"], &group, &|_| true)?;
            if !facts.contains(role) {
                return Err(format!("the derivation does not reach `{role}`"));
            }
            detail.push_str("、対象の役はすべてのカードが公開されれば推理で届く");
        }
        Ok(detail)
    }

    fn early(&self, claim: &'a Value) -> Result<String, String> {
        let player = text(claim, "player")?;
        let cards = texts(claim, "cards")?;
        let (facts, _) = self.derivation(&claim["derivation"], &[player], &|card| cards.contains(&card))?;
        match facts.contains(self.goal) {
            true => Ok(format!("{player} はカード {} 枚で犯人に届く", cards.len())),
            false => Err("the derivation does not reach the culprit".to_string()),
        }
    }

    fn no_early(&self, claim: &'a Value) -> Result<String, String> {
        let player = text(claim, "player")?;
        let relevant = texts(claim, "relevant")?;
        let limit = claim["limit"].as_u64().ok_or("`limit` is missing")? as usize;
        let cone = self.cone(&[self.goal]);
        for card in self.cards.iter().filter(|card| !relevant.contains(&card.name)) {
            let out_of_reach = card.gone
                || card.round > 1
                || card.only.as_ref().is_some_and(|only| !only.contains(&player));
            if !out_of_reach && card.gives.iter().any(|fact| cone.contains(fact)) {
                return Err(format!("card `{}` matters but is not listed as relevant", card.name));
            }
        }
        let mut count = 0;
        subsets(relevant.len(), limit, &mut |chosen| {
            count += 1;
            let own: Vec<&str> = chosen.iter().map(|index| relevant[*index]).collect();
            match self.closure(&|card| own.contains(&card), &[player]).contains(self.goal) {
                true => Err(format!("`{player}` reaches the culprit with {own:?}")),
                false => Ok(()),
            }
        })?;
        Ok(format!("{player} のカードの選び方 {count} 通りをすべて調べた"))
    }
}

pub fn verify(certificate: &Value) -> Result<Vec<String>, String> {
    let checker = Checker::new(&certificate["model"])?;
    let mut lines = Vec::new();
    for claim in items(certificate, "claims")? {
        let kind = text(claim, "claim")?;
        let name = claim["name"].as_str().unwrap_or(kind);
        let result = match kind {
            "robust" => checker.robust(claim),
            "cut" => checker.cut(claim),
            "early" => checker.early(claim),
            "no-early" => checker.no_early(claim),
            "power" => checker.power(claim),
            "action" => checker.action(claim),
            other => Err(format!("unknown claim `{other}`")),
        };
        match result {
            Ok(detail) => lines.push(format!("{name}: {detail}")),
            Err(message) => return Err(format!("claim `{name}` was rejected: {message}")),
        }
    }
    for view in certificate["views"].as_array().into_iter().flatten() {
        let name = view["name"].as_str().unwrap_or("view");
        for line in verify(view)? {
            lines.push(format!("{name} / {line}"));
        }
    }
    Ok(lines)
}
