use llama_cpp_2::context::params::{LlamaContextParams, LlamaPoolingType};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::token::LlamaToken;
use serde::{Deserialize, Serialize};
use std::fs;
use std::num::NonZeroU32;
use std::time::Instant;

const SHARED: i32 = 0;

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default)
}

type Failure = Box<dyn std::error::Error>;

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

#[derive(Serialize)]
struct Judged<'a> {
    owner: &'a str,
    secret: &'a str,
    sentence: &'a str,
    label: bool,
    score: f64,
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

    fn score(&self, state: &[f32]) -> f64 {
        self.weights.iter().zip(state).map(|(weight, value)| weight * f64::from(*value)).sum::<f64>() + self.bias
    }
}

#[derive(Default, Debug)]
struct Spent {
    tokenize: f64,
    prefix: f64,
    sentences: f64,
    readout: f64,
}

fn shared_prefix_length(prompts: &[Vec<LlamaToken>]) -> usize {
    let first = &prompts[0];
    let shortest = prompts.iter().map(Vec::len).min().unwrap_or(0);
    let common = (0..shortest).take_while(|&position| prompts.iter().all(|prompt| prompt[position] == first[position])).count();
    common.min(shortest.saturating_sub(1))
}

fn last_token_states(context: &mut LlamaContext, batch: &mut LlamaBatch, prompts: &[Vec<LlamaToken>], spent: &mut Spent, sentences_per_batch: usize) -> Result<Vec<Vec<f32>>, Failure> {
    let shared = shared_prefix_length(prompts);
    batch.clear();
    context.clear_kv_cache();
    let prefix_started = Instant::now();
    if shared > 0 {
        for (position, token) in prompts[0][..shared].iter().enumerate() {
            batch.add(*token, position as i32, &[SHARED], false)?;
        }
        context.decode(batch)?;
    }
    spent.prefix += prefix_started.elapsed().as_secs_f64();
    let mut states = Vec::with_capacity(prompts.len());
    for chunk in prompts.chunks(sentences_per_batch) {
        batch.clear();
        let mut outputs = Vec::with_capacity(chunk.len());
        for (offset, prompt) in chunk.iter().enumerate() {
            let sequence = offset as i32 + 1;
            if shared > 0 {
                context.kv_cache_seq_cp(SHARED, sequence, None, None)?;
            }
            for position in shared..prompt.len() {
                batch.add(prompt[position], position as i32, &[sequence], position + 1 == prompt.len())?;
            }
            outputs.push(batch.n_tokens() - 1);
        }
        let sentences_started = Instant::now();
        context.decode(batch)?;
        spent.sentences += sentences_started.elapsed().as_secs_f64();
        let readout_started = Instant::now();
        for index in outputs {
            states.push(context.embeddings_ith(index)?.to_vec());
        }
        spent.readout += readout_started.elapsed().as_secs_f64();
        for offset in 0..chunk.len() {
            context.kv_cache_seq_rm(offset as i32 + 1, None, None)?;
        }
    }
    Ok(states)
}

fn main() -> Result<(), Failure> {
    let arguments: Vec<String> = std::env::args().collect();
    let (model_path, probe_path, pairs_path, out_path, states_path) = match arguments.as_slice() {
        [_, model, probe, pairs, out] => (model, probe, pairs, out, None),
        [_, model, probe, pairs, out, states] => (model, probe, pairs, out, Some(states)),
        _ => return Err("usage: judge-embedded <model.gguf> <probe.json> <pairs.jsonl> <out.jsonl> [states.f32]".into()),
    };
    let probe: Probe = serde_json::from_str(&fs::read_to_string(probe_path)?)?;
    let pairs: Vec<Pair> = fs::read_to_string(pairs_path)?.lines().map(serde_json::from_str).collect::<Result<_, _>>()?;
    let mut backend = LlamaBackend::init()?;
    backend.void_logs();
    let model = LlamaModel::load_from_file(&backend, model_path, &LlamaModelParams::default().with_n_gpu_layers(999))?;
    let sentences_per_batch = setting("JUDGE_BATCH", 32);
    let context_tokens = setting("JUDGE_CTX", 16384) as u32;
    let flash = match setting("JUDGE_FLASH", 2) {
        0 => llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_DISABLED,
        1 => llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_ENABLED,
        _ => llama_cpp_sys_2::LLAMA_FLASH_ATTN_TYPE_AUTO,
    };
    let parameters = LlamaContextParams::default()
        .with_n_ctx(NonZeroU32::new(context_tokens))
        .with_n_batch(context_tokens)
        .with_n_ubatch(context_tokens)
        .with_n_seq_max(sentences_per_batch as u32 + 1)
        .with_flash_attention_policy(flash)
        .with_kv_unified(setting("JUDGE_UNIFIED", 1) == 1)
        .with_embeddings(true)
        .with_pooling_type(LlamaPoolingType::None);
    let mut context = model.new_context(&backend, parameters)?;
    let vocabulary = model.vocab();

    let mut order: Vec<usize> = (0..pairs.len()).collect();
    order.sort_by_key(|&index| (&pairs[index].cast, &pairs[index].owner, &pairs[index].secret));
    let mut scores = vec![0.0; pairs.len()];
    let mut states: Vec<Vec<f32>> = vec![Vec::new(); pairs.len()];
    let mut computed_tokens = 0;
    let mut spent = Spent::default();
    let mut groups = 0;
    let mut batch = LlamaBatch::new(context_tokens as usize, 1);
    let mut total_tokens = 0;
    let started = Instant::now();
    for group in order.chunk_by(|&a, &b| (&pairs[a].cast, &pairs[a].owner, &pairs[a].secret) == (&pairs[b].cast, &pairs[b].owner, &pairs[b].secret)) {
        groups += 1;
        let tokenize_started = Instant::now();
        let prompts: Vec<Vec<LlamaToken>> = group.iter().map(|&index| vocabulary.tokenize(probe.prompt(&pairs[index]).as_bytes(), true, true)).collect();
        spent.tokenize += tokenize_started.elapsed().as_secs_f64();
        let shared = shared_prefix_length(&prompts);
        total_tokens += prompts.iter().map(Vec::len).sum::<usize>();
        computed_tokens += shared + prompts.iter().map(|prompt| prompt.len() - shared).sum::<usize>();
        for (&index, state) in group.iter().zip(last_token_states(&mut context, &mut batch, &prompts, &mut spent, sentences_per_batch)?) {
            if state.len() != probe.weights.len() {
                return Err(format!("state has {} values, probe expects {}", state.len(), probe.weights.len()).into());
            }
            scores[index] = probe.score(&state);
            states[index] = state;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();

    let mut lines = String::new();
    let (mut hits, mut false_alarms, mut positives) = (0, 0, 0);
    for (pair, score) in pairs.iter().zip(&scores) {
        let flagged = *score >= probe.threshold;
        positives += pair.label as usize;
        hits += (flagged && pair.label) as usize;
        false_alarms += (flagged && !pair.label) as usize;
        lines.push_str(&serde_json::to_string(&Judged { owner: &pair.owner, secret: &pair.secret, sentence: &pair.sentence, label: pair.label, score: *score, flagged })?);
        lines.push('\n');
    }
    fs::write(out_path, lines)?;
    if let Some(path) = states_path {
        let bytes: Vec<u8> = states.iter().flatten().flat_map(|value| value.to_le_bytes()).collect();
        fs::write(path, bytes)?;
    }
    println!("groups={groups} {spent:?}");
    println!(
        "model={} pairs={} seconds={:.1} pairs_per_second={:.1} tokens={} computed_tokens={} flagged_positive={}/{} flagged_negative={}",
        probe.model,
        pairs.len(),
        elapsed,
        pairs.len() as f64 / elapsed,
        total_tokens,
        computed_tokens,
        hits,
        positives,
        false_alarms
    );
    Ok(())
}
