use crate::prose::Handout;
use crate::rules::{Class, Record};
use crate::truth::Event;

pub struct HandoutResult {
    pub handout: Handout,
    pub records: Vec<Record>,
}

pub struct PairOutcome {
    pub event_index: usize,
    pub owner: String,
    pub handout_index: usize,
    pub matched: bool,
    pub matched_strict: bool,
    pub matching_records: Vec<usize>,
    pub source_records: Vec<usize>,
}

pub struct FalseExtraction {
    pub handout_index: usize,
    pub record_index: usize,
}

pub struct Evaluation {
    pub pairs: Vec<PairOutcome>,
    pub ownerless_events: Vec<usize>,
    pub false_extractions: Vec<FalseExtraction>,
}

pub fn record_matches(record: &Record, event: &Event) -> bool {
    if record.class != Class::Read {
        return false;
    }
    if record.place.as_deref() != Some(event.place.as_str()) {
        return false;
    }
    if !record.who.iter().any(|w| event.who.contains(w)) {
        return false;
    }
    let (Some(record_start), Some(record_end)) =
        (record.start.or(record.end), record.end.or(record.start))
    else {
        return false;
    };
    let event_end = event.end.unwrap_or(event.start);
    let overlaps = record_start <= event_end && event.start <= record_end;
    let starts_close = record
        .start
        .is_some_and(|start| start.abs_diff(event.start) <= 5);
    overlaps || starts_close
}

pub fn evaluate(results: &[HandoutResult], events: &[Event]) -> Evaluation {
    let mut pairs = Vec::new();
    let mut ownerless_events = Vec::new();
    for (event_index, event) in events.iter().enumerate() {
        let mut has_owner = false;
        for (handout_index, result) in results.iter().enumerate() {
            let owner = &result.handout.character;
            if !event.who.contains(owner) {
                continue;
            }
            has_owner = true;
            let matching_records: Vec<usize> = result
                .records
                .iter()
                .enumerate()
                .filter(|(_, record)| record_matches(record, event))
                .map(|(index, _)| index)
                .collect();
            let matched_strict = matching_records
                .iter()
                .any(|&index| result.records[index].who.contains(owner));
            let source_records = result
                .handout
                .sentences
                .iter()
                .enumerate()
                .filter(|(_, sentence)| sentence.oracle_labels.contains(&event.name))
                .map(|(index, _)| index)
                .collect();
            pairs.push(PairOutcome {
                event_index,
                owner: owner.clone(),
                handout_index,
                matched: !matching_records.is_empty(),
                matched_strict,
                matching_records,
                source_records,
            });
        }
        if !has_owner {
            ownerless_events.push(event_index);
        }
    }
    let mut false_extractions = Vec::new();
    for (handout_index, result) in results.iter().enumerate() {
        for (record_index, record) in result.records.iter().enumerate() {
            if record.class == Class::Read && !events.iter().any(|e| record_matches(record, e)) {
                false_extractions.push(FalseExtraction {
                    handout_index,
                    record_index,
                });
            }
        }
    }
    Evaluation {
        pairs,
        ownerless_events,
        false_extractions,
    }
}
