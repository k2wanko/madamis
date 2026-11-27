mod action;
mod analyzer;
mod assets;
mod bench;
mod check;
mod endings;
mod entities;
mod eval;
mod explore;
mod r#gen;
mod judge;
mod knows;
mod md;
mod play;
mod prose;
mod report;
mod rules;
mod scenario;
mod timeline;
mod truth;
mod v2;
mod verify;

use analyzer::Analyzer;
use entities::Entities;
use eval::HandoutResult;
use rules::Extractor;
use std::error::Error;
use std::fs;
use std::path::PathBuf;

const HANDOUT_FILES: &[&str] = &["霧見誠.md", "早瀬透.md", "白石冴.md"];

fn option_value(args: &[String], name: &str) -> Result<Option<PathBuf>, Box<dyn Error>> {
    match args.iter().position(|a| a == name) {
        Some(position) => Ok(Some(PathBuf::from(
            args.get(position + 1)
                .ok_or_else(|| format!("{name} needs a value"))?,
        ))),
        None => Ok(None),
    }
}

fn run_v2(crate_dir: &std::path::Path, args: &[String], brief: bool) -> Result<(), Box<dyn Error>> {
    let positional = args.get(2).filter(|argument| brief && !argument.starts_with("--"));
    let scenario_dir = match (option_value(args, "--scenario")?, positional) {
        (Some(dir), _) => dir,
        (None, Some(dir)) => PathBuf::from(dir),
        (None, None) => crate_dir.join("../../examples/霧見館の遺言-v2"),
    };
    let certificate = option_value(args, "--certificate")?;
    let truth_file = if brief || args.iter().any(|a| a == "--no-truth") {
        None
    } else {
        Some(
            option_value(args, "--truth")?
                .unwrap_or_else(|| crate_dir.join("../../examples/霧見館の遺言/truth/出来事.mdm")),
        )
    };
    let out_file =
        option_value(args, "--out")?.unwrap_or_else(|| crate_dir.join("out/report_v2.md"));
    let judge = match (option_value(args, "--judge-url")?, option_value(args, "--judge-probe")?) {
        (Some(url), Some(probe)) => Some(judge::Judge::connect(&url.to_string_lossy(), &probe)?),
        (None, None) => None,
        _ => return Err("--judge-url and --judge-probe must be given together".into()),
    };
    let judge_dump = option_value(args, "--judge-dump")?;
    let has_errors = v2::run(&v2::Options {
        scenario_dir: &scenario_dir,
        truth_file: truth_file.as_deref(),
        out_file: &out_file,
        judge: judge.as_ref(),
        write_marks: args.iter().any(|argument| argument == "--write-marks"),
        brief,
        certificate: certificate.as_deref(),
        judge_dump: judge_dump.as_deref(),
    })?;
    if has_errors {
        std::process::exit(1);
    }
    Ok(())
}

fn run_print(crate_dir: &std::path::Path, args: &[String]) -> Result<(), Box<dyn Error>> {
    let scenario_dir = option_value(args, "--scenario")?
        .unwrap_or_else(|| crate_dir.join("../../examples/霧見館の遺言-v2"));
    let out_dir = option_value(args, "--out")?.unwrap_or_else(|| crate_dir.join("out/print"));
    v2::print(&scenario_dir, &out_dir)
}

fn main() -> Result<(), Box<dyn Error>> {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let scenario_dir = crate_dir.join("../../examples/霧見館の遺言");
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|a| a.as_str()) {
        Some("v2") => return run_v2(&crate_dir, &args, false),
        Some("check") => return run_v2(&crate_dir, &args, true),
        Some("gen") => return r#gen::run(&args),
        Some("bench") => return bench::run(),
        Some("verify") => {
            let path = args.get(2).ok_or("usage: extract verify <certificate.json>")?;
            let certificate = serde_json::from_str(&fs::read_to_string(path)?)?;
            for line in verify::verify(&certificate)? {
                println!("確認: {line}");
            }
            return Ok(());
        }
        Some("print") => return run_print(&crate_dir, &args),
        Some("v1") | None => {}
        Some(other) if other.starts_with("--") => {}
        Some(other) => {
            return Err(format!("unknown mode `{other}`. usage: extract [check|verify|gen|bench|v1|v2|print] [options]").into());
        }
    }
    let dump_tokens = args.iter().any(|a| a == "--tokens");

    let entities = Entities::load(&crate_dir.join("entities.json"))?;
    let analyzer = Analyzer::new(&entities)?;
    let extractor = Extractor {
        analyzer: &analyzer,
        entities: &entities,
        default_day: 1,
    };

    if let Some(position) = args.iter().position(|a| a == "--text") {
        let text = args.get(position + 1).ok_or("--text needs a value")?;
        for (label, input) in [
            ("raw", text.clone()),
            ("normalized", analyzer::normalize_spaces(text)),
        ] {
            println!("[{label}] {input}");
            for tok in analyzer.tokenize(&input)? {
                println!(
                    "    {}\t{}\t{}\t{}",
                    tok.surface, tok.pos, tok.pos1, tok.base
                );
            }
        }
        return Ok(());
    }

    let mut results = Vec::new();
    for file in HANDOUT_FILES {
        let handout = prose::load_handout(&scenario_dir.join("handouts").join(file))?;
        if dump_tokens {
            println!("== {} ({}) ==", handout.file, handout.character);
            for sentence in &handout.sentences {
                println!("L{} {}", sentence.line, sentence.text);
                for tok in extractor.tokens_of(&sentence.text)? {
                    println!(
                        "    {}\t{}\t{}\t{}",
                        tok.surface, tok.pos, tok.pos1, tok.base
                    );
                }
            }
            continue;
        }
        let records = extractor.extract(&handout)?;
        results.push(HandoutResult { handout, records });
    }
    if dump_tokens {
        return Ok(());
    }

    let events = truth::load_events(&scenario_dir.join("truth/出来事.mdm"))?;
    let evaluation = eval::evaluate(&results, &events);
    let report_text = report::render(&results, &events, &evaluation, lindera::get_version());

    let out_dir = crate_dir.join("out");
    fs::create_dir_all(&out_dir)?;
    let all_records: Vec<&rules::Record> = results.iter().flat_map(|r| r.records.iter()).collect();
    fs::write(
        out_dir.join("extracted.json"),
        serde_json::to_string_pretty(&all_records)?,
    )?;
    fs::write(out_dir.join("report.md"), &report_text)?;
    println!("{report_text}");
    Ok(())
}
