use crate::eval::{Evaluation, HandoutResult};
use crate::rules::{Class, Motion, Record};
use crate::truth::Event;
use std::fmt::Write;

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

fn motion_label(motion: Option<Motion>) -> &'static str {
    match motion {
        Some(Motion::Arrive) => "到着",
        Some(Motion::Stay) => "滞在",
        Some(Motion::Leave) => "退出",
        Some(Motion::Pass) => "通過",
        None => "-",
    }
}

fn time_label(start: Option<String>, end: Option<String>) -> String {
    match (start, end) {
        (Some(s), Some(e)) => format!("{s}..{e}"),
        (Some(s), None) => s,
        (None, Some(e)) => format!("..{e}"),
        (None, None) => "-".to_string(),
    }
}

fn record_time(record: &Record) -> String {
    let mut label = time_label(record.start_text.clone(), record.end_text.clone());
    if label == "-"
        && let Some(coarse) = &record.coarse_time
    {
        label = format!("粗い時間帯:{coarse}");
    }
    if record.inherited {
        label.push_str(" (継承)");
    }
    if record.time_approx {
        label.push_str(" (約)");
    }
    label
}

fn missing_label(record: &Record) -> String {
    record
        .missing
        .iter()
        .map(|field| match field.as_str() {
            "place" => "場所",
            "time" => "時刻",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn event_time(event: &Event) -> String {
    let start = crate::rules::format_minutes(event.start);
    match event.end {
        Some(end) => format!("{start}..{}", crate::rules::format_minutes(end)),
        None => start,
    }
}

fn record_summary(record: &Record) -> String {
    format!(
        "L{} 「{}」 → who={} / place={} / {} / {}",
        record.line,
        record.sentence,
        record.who.join("・"),
        record.place.as_deref().unwrap_or("-"),
        motion_label(record.motion),
        record_time(record)
    )
}

fn percent(numerator: usize, denominator: usize) -> String {
    if denominator == 0 {
        return "n/a".to_string();
    }
    format!("{:.1}%", numerator as f64 * 100.0 / denominator as f64)
}

const ASSUMPTIONS: &[&str] = &[
    "文として数えるもの: front matter・見出し・空行・括弧だけの断片(例:「(5 点)」)を除いた、「。」で区切った文。箇条書きの 1 項目は 1 段落として扱う。",
    "脚注 `[^…]` は解析の前にすべて除去している。抽出規則は脚注を一切見ていない。脚注ラベルは、この評価側が「対応文」を特定するためだけに使っている。",
    "「…」だけの文(台詞)は out_of_scope。文中の引用は中身を伏せたうえで解析する。",
    "数字と日本語の間の半角スペースは解析前に取り除く。lindera は空白を捨てるが、辞書語は空白をまたいで一致しないため(「1 階の廊下」が登録語「1階の廊下」に一致しない)。",
    "時刻: `N 時 [M 分|半] [ごろ|すぎ] [から|まで|〜]` を時計時刻として読む。夕方・今夜などの粗い時間帯は時計時刻に数えないので、それだけでは read にならない。",
    "場所の読み: 「Pで+動詞」=滞在(ただし出る・別れる系は退出、行く・通る系は読まない)、「Pに/へ/まで+移動動詞」=到着、「Pに+滞在・いる」=滞在、「Pを+出る系」=退出、「Pを+通る系」=通過、「Pから+移動動詞」=退出。「Pの前/横」などの近傍語、「戻る途中」、否定形、「Pの+名詞」(連体修飾)は場所として読まない。",
    "退出(leave)は「その時刻までそこにいた」証拠として、終了時刻だけを持つ記録にして一致判定に使う。",
    "人物: が/は/も の付いた人物が主語。無ければ handout の人物。「あなた」も handout の人物。「A、B、Cと」「Xと会う」「Xを訪ねる」の X は同席者。主語は場所を支配する述語と同じ述語に係るものだけを採る。",
    "時刻の継承: 同じ段落の直前の文が文中に明示の時刻(時計または粗い時間帯)を持ち、当該文自身に時刻がなく、人物・場所・移動動詞のいずれかに触れている場合のみ。連鎖しない。場所と人物は継承しない。",
    "一致判定: 場所が等しい、抽出した人物の少なくとも 1 人が event の who に含まれる、時間帯が重なる(または抽出 start が event の start の ±5 分以内)。read 記録が一致する event を 1 つでも持てばそのペアは「一致」。",
    "再現率の分母: who に handout 所有者(誠・透・冴)を含む (event, 所有者) ペアすべて。seen_by と sees は参加者に含めない。",
    "entities.json の別名・部屋の対応は、文章を読んだうえで手で書いた。別名を見つける力は評価していない。",
];

pub fn render(
    results: &[HandoutResult],
    events: &[Event],
    eval: &Evaluation,
    lindera_version: &str,
) -> String {
    let mut out = String::new();
    let total_pairs = eval.pairs.len();
    let matched = eval.pairs.iter().filter(|p| p.matched).count();
    let matched_strict = eval.pairs.iter().filter(|p| p.matched_strict).count();
    let with_source: Vec<_> = eval
        .pairs
        .iter()
        .filter(|p| !p.source_records.is_empty())
        .collect();
    let with_source_matched = with_source.iter().filter(|p| p.matched).count();
    let reachable_events = events.len() - eval.ownerless_events.len();
    let matched_events = (0..events.len())
        .filter(|&index| {
            eval.pairs
                .iter()
                .any(|p| p.event_index == index && p.matched)
        })
        .count();

    writeln!(out, "# 抽出プロトタイプ 評価レポート\n").unwrap();
    writeln!(
        out,
        "形態素解析: lindera {lindera_version}(埋め込み IPADIC + entities.json から生成したユーザー辞書)。規則のみで、AI/LLM は使っていない。\n"
    )
    .unwrap();
    writeln!(out, "## 1. 要約\n").unwrap();
    writeln!(
        out,
        "- 真値の event: {} 件(handout 所有者が参加するもの {} 件、参加者なし {} 件)",
        events.len(),
        reachable_events,
        eval.ownerless_events.len()
    )
    .unwrap();
    writeln!(out, "- 評価対象の (event, 所有者) ペア: {total_pairs} 件").unwrap();
    writeln!(
        out,
        "- 再現率(仕様どおりの一致規則): **{matched} / {total_pairs} = {}**",
        percent(matched, total_pairs)
    )
    .unwrap();
    writeln!(
        out,
        "- 再現率(厳密: 一致した抽出の who に所有者本人が含まれることも要求): {matched_strict} / {total_pairs} = {}",
        percent(matched_strict, total_pairs)
    )
    .unwrap();
    writeln!(
        out,
        "- event 単位(所有者が参加する event のうち 1 ペア以上一致): {matched_events} / {reachable_events} = {}",
        percent(matched_events, reachable_events)
    )
    .unwrap();
    writeln!(
        out,
        "- 参考: 脚注ラベルで対応文を特定できたペアに限った再現率: {with_source_matched} / {} = {}",
        with_source.len(),
        percent(with_source_matched, with_source.len())
    )
    .unwrap();
    writeln!(
        out,
        "- 偽の抽出(read だがどの event にも一致しない): {} 件\n",
        eval.false_extractions.len()
    )
    .unwrap();

    writeln!(out, "## 2. (event, 所有者) ペアごとの結果\n").unwrap();
    writeln!(
        out,
        "「対応文」は脚注ラベル(抽出には一切使っていない)から評価側だけで特定した、その event を書いた文。\n"
    )
    .unwrap();
    writeln!(
        out,
        "| event | 時刻 | 場所 | 所有者 | 結果 | 抽出された記録 / 対応文と抽出結果 |"
    )
    .unwrap();
    writeln!(out, "|---|---|---|---|---|---|").unwrap();
    for pair in &eval.pairs {
        let event = &events[pair.event_index];
        let result = &results[pair.handout_index];
        let verdict = if pair.matched { "一致" } else { "未一致" };
        let detail = if pair.matched {
            pair.matching_records
                .iter()
                .map(|&i| record_summary(&result.records[i]))
                .collect::<Vec<_>>()
                .join("<br>")
        } else if pair.source_records.is_empty() {
            "対応文なし(この handout に脚注ラベル付きの該当記述が無い)".to_string()
        } else {
            pair.source_records
                .iter()
                .map(|&i| {
                    let record = &result.records[i];
                    format!(
                        "{} [class={}, 欠落={}, 備考={}]",
                        record_summary(record),
                        record.class.label(),
                        if record.missing.is_empty() {
                            "-".to_string()
                        } else {
                            missing_label(record)
                        },
                        if record.notes.is_empty() {
                            "-".to_string()
                        } else {
                            record.notes.join("; ")
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("<br>")
        };
        writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            cell(&event.name),
            event_time(event),
            cell(&event.place),
            cell(&pair.owner),
            verdict,
            cell(&detail)
        )
        .unwrap();
    }

    writeln!(out, "\n## 3. 所有者が誰も参加しない event\n").unwrap();
    for &index in &eval.ownerless_events {
        let event = &events[index];
        let death = match &event.death {
            Some(person) => format!(" / 死亡: {person}"),
            None => String::new(),
        };
        writeln!(
            out,
            "- {} ({} / {} / who={}{})",
            event.name,
            event_time(event),
            event.place,
            event.who.join("・"),
            death
        )
        .unwrap();
    }

    writeln!(
        out,
        "\n## 4. 偽の抽出(read だがどの event にも一致しない)\n"
    )
    .unwrap();
    if eval.false_extractions.is_empty() {
        writeln!(out, "なし").unwrap();
    }
    for fe in &eval.false_extractions {
        let result = &results[fe.handout_index];
        writeln!(
            out,
            "- {} {}",
            result.handout.file,
            record_summary(&result.records[fe.record_index])
        )
        .unwrap();
    }

    writeln!(out, "\n## 5. handout ごとの分類件数\n").unwrap();
    writeln!(out, "| handout | read | unreadable | out_of_scope | 計 |").unwrap();
    writeln!(out, "|---|---|---|---|---|").unwrap();
    let mut totals = [0usize; 3];
    for result in results {
        let count = |class: Class| result.records.iter().filter(|r| r.class == class).count();
        let counts = [
            count(Class::Read),
            count(Class::Unreadable),
            count(Class::OutOfScope),
        ];
        for (total, value) in totals.iter_mut().zip(counts) {
            *total += value;
        }
        writeln!(
            out,
            "| {} | {} | {} | {} | {} |",
            result.handout.file,
            counts[0],
            counts[1],
            counts[2],
            result.records.len()
        )
        .unwrap();
    }
    writeln!(
        out,
        "| 合計 | {} | {} | {} | {} |",
        totals[0],
        totals[1],
        totals[2],
        totals.iter().sum::<usize>()
    )
    .unwrap();

    writeln!(out, "\n## 6. read と判定した全記録\n").unwrap();
    writeln!(
        out,
        "| handout:行 | 文 | who | 場所 | 動き | 時刻 | 一致した event |"
    )
    .unwrap();
    writeln!(out, "|---|---|---|---|---|---|---|").unwrap();
    for result in results {
        for record in result.records.iter().filter(|r| r.class == Class::Read) {
            let matched_events: Vec<&str> = events
                .iter()
                .filter(|e| crate::eval::record_matches(record, e))
                .map(|e| e.name.as_str())
                .collect();
            writeln!(
                out,
                "| {}:{} | {} | {} | {} | {} | {} | {} |",
                result.handout.file,
                record.line,
                cell(&record.sentence),
                record.who.join("・"),
                record.place.as_deref().unwrap_or("-"),
                motion_label(record.motion),
                record_time(record),
                if matched_events.is_empty() {
                    "(なし)".to_string()
                } else {
                    matched_events.join(" / ")
                }
            )
            .unwrap();
        }
    }

    writeln!(out, "\n## 7. unreadable 全文と欠けているもの\n").unwrap();
    writeln!(
        out,
        "| handout:行 | 文 | 欠けているもの | 抽出できた部分 | 備考 |"
    )
    .unwrap();
    writeln!(out, "|---|---|---|---|---|").unwrap();
    for result in results {
        for record in result
            .records
            .iter()
            .filter(|r| r.class == Class::Unreadable)
        {
            writeln!(
                out,
                "| {}:{} | {} | {} | who={} / place={} / {} | {} |",
                result.handout.file,
                record.line,
                cell(&record.sentence),
                missing_label(record),
                record.who.join("・"),
                record.place.as_deref().unwrap_or("-"),
                record_time(record),
                if record.notes.is_empty() {
                    "-".to_string()
                } else {
                    cell(&record.notes.join("; "))
                }
            )
            .unwrap();
        }
    }

    writeln!(out, "\n## 8. 前提と定義\n").unwrap();
    for item in ASSUMPTIONS {
        writeln!(out, "- {item}").unwrap();
    }

    out
}
