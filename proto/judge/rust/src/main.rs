use serde::{Deserialize, Serialize};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const WORKERS: usize = 4;

#[derive(Deserialize)]
struct Probe {
    model: String,
    template: String,
    weights: Vec<f64>,
    bias: f64,
    threshold: f64,
}

#[derive(Deserialize)]
struct Pair {
    cast: String,
    owner: String,
    secret: String,
    sentence: String,
    label: bool,
}

#[derive(Deserialize)]
struct Embedded {
    embedding: Vec<Vec<f64>>,
}

#[derive(Serialize)]
struct Judged<'a> {
    owner: &'a str,
    secret: &'a str,
    sentence: &'a str,
    label: bool,
    score: f64,
    probability: f64,
    flagged: bool,
}

impl Probe {
    fn prompt(&self, pair: &Pair) -> String {
        self.template
            .replace("{cast}", &pair.cast)
            .replace("{owner}", &pair.owner)
            .replace("{sentence}", &pair.sentence)
            .replace("{secret}", &pair.secret)
    }

    fn score(&self, state: &[f64]) -> f64 {
        self.weights.iter().zip(state).map(|(weight, value)| weight * value).sum::<f64>() + self.bias
    }
}

fn last_token_state(url: &str, prompt: &str) -> Result<Vec<f64>, Box<dyn std::error::Error + Send + Sync>> {
    let body = serde_json::json!({"content": prompt, "embd_normalize": -1});
    let mut response: Vec<Embedded> = ureq::post(&format!("{url}/embedding")).send_json(body)?.into_json()?;
    Ok(response.remove(0).embedding.remove(0))
}

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let arguments: Vec<String> = std::env::args().collect();
    let [_, url, probe_path, pairs_path, out_path] = arguments.as_slice() else {
        return Err("usage: judge <server url> <probe.json> <pairs.jsonl> <out.jsonl>".into());
    };
    let probe: Probe = serde_json::from_str(&fs::read_to_string(probe_path)?)?;
    let pairs: Vec<Pair> = fs::read_to_string(pairs_path)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let scores = Mutex::new(vec![0.0; pairs.len()]);
    let next = AtomicUsize::new(0);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS)
            .map(|_| {
                scope.spawn(|| -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(pair) = pairs.get(index) else { return Ok(()) };
                        let state = last_token_state(url, &probe.prompt(pair))?;
                        if state.len() != probe.weights.len() {
                            return Err(format!("state has {} values, probe expects {}", state.len(), probe.weights.len()).into());
                        }
                        scores.lock().unwrap()[index] = probe.score(&state);
                    }
                })
            })
            .collect();
        workers.into_iter().try_for_each(|worker| worker.join().unwrap())
    })?;
    let elapsed = started.elapsed().as_secs_f64();
    let scores = scores.into_inner().unwrap();
    let mut lines = String::new();
    let (mut hits, mut false_alarms, mut positives) = (0, 0, 0);
    for (pair, score) in pairs.iter().zip(&scores) {
        let flagged = *score >= probe.threshold;
        positives += pair.label as usize;
        hits += (flagged && pair.label) as usize;
        false_alarms += (flagged && !pair.label) as usize;
        let judged = Judged {
            owner: &pair.owner,
            secret: &pair.secret,
            sentence: &pair.sentence,
            label: pair.label,
            score: *score,
            probability: 1.0 / (1.0 + (-score).exp()),
            flagged,
        };
        lines.push_str(&serde_json::to_string(&judged)?);
        lines.push('\n');
    }
    fs::write(out_path, lines)?;
    println!(
        "model={} pairs={} seconds={:.1} pairs_per_second={:.1} flagged_positive={}/{} flagged_negative={}",
        probe.model,
        pairs.len(),
        elapsed,
        pairs.len() as f64 / elapsed,
        hits,
        positives,
        false_alarms
    );
    Ok(())
}
