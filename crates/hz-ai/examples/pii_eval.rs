//! Local PII masking evaluation tool.
//!
//! Runs the production [`hz_ai::pii_local`] pipeline over a synthetic JSONL
//! evaluation file (such as `crates/hz-ai/testdata/pii_sample.jsonl` or a
//! private evaluation set) and writes `items.jsonl` + a Markdown `report.md`.
//!
//! Modes:
//! - `--mode empty`: deterministic rules only (offline rules + suffix rules)
//! - `--mode oracle`: labelled spans as model output (verifies the pipeline)
//! - `--mode server`: live local server (`--url`, `--model`, `--format llama|geniex`)
//! - `--mode replay --replay <items.jsonl>`: rescore saved raw model answers

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use hz_ai::pii_local::{
    ApplyReport, LocalPiiClient, LocalPiiConfig, LocalPiiWireFormat, LocalRiskHint, MaskKind,
    PiiSpan, SpanKind, mask_from_ruled_and_spans, parse_model_content, rule_mask,
};
use serde::{Deserialize, Serialize};

const CORE_KINDS: [&str; 4] = ["PERSON", "SCHOOL", "PLACE", "ORG"];

#[derive(Deserialize, Clone)]
struct Entity {
    text: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    formatted: bool,
}

#[derive(Deserialize, Clone)]
struct Keep {
    text: String,
    why: String,
}

#[derive(Deserialize, Clone)]
struct Item {
    id: String,
    lang: String,
    kind: String,
    text: String,
    #[serde(default)]
    entities: Vec<Entity>,
    #[serde(default)]
    keep: Vec<Keep>,
    #[serde(default)]
    either: Vec<String>,
    #[serde(default)]
    crisis: bool,
    #[serde(default)]
    template: String,
}

#[derive(Deserialize)]
struct PreviousItem {
    id: String,
    #[serde(default)]
    raw: String,
    error: Option<String>,
    wall_ms: Option<f64>,
    server_ms: Option<f64>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    #[serde(default)]
    thought: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Empty,
    Oracle,
    Server,
    Replay,
}

struct Args {
    eval: PathBuf,
    out: PathBuf,
    mode: Mode,
    url: String,
    model: String,
    api_key_env: Option<String>,
    wire_format: LocalPiiWireFormat,
    limit: Option<usize>,
    lang: Option<String>,
    only: Option<String>,
    timeout_secs: u64,
    max_tokens: u32,
    replay: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        eval: PathBuf::new(),
        out: PathBuf::from("out-pii-eval"),
        mode: Mode::Oracle,
        url: "http://127.0.0.1:9931".into(),
        model: String::new(),
        api_key_env: None,
        wire_format: LocalPiiWireFormat::LlamaServer,
        limit: None,
        lang: None,
        only: None,
        timeout_secs: 120,
        max_tokens: 768,
        replay: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--eval" => args.eval = PathBuf::from(value()?),
            "--out" => args.out = PathBuf::from(value()?),
            "--mode" => {
                args.mode = match value()?.as_str() {
                    "empty" => Mode::Empty,
                    "oracle" => Mode::Oracle,
                    "server" => Mode::Server,
                    "replay" => Mode::Replay,
                    other => return Err(format!("unknown --mode {other}")),
                };
            }
            "--url" => args.url = value()?,
            "--model" => args.model = value()?,
            "--api-key-env" => args.api_key_env = Some(value()?),
            "--format" => {
                args.wire_format = match value()?.as_str() {
                    "llama" | "grammar" => LocalPiiWireFormat::LlamaServer,
                    "geniex" => LocalPiiWireFormat::GenieX,
                    other => return Err(format!("unknown --format {other}")),
                };
            }
            "--limit" => {
                args.limit = Some(value()?.parse().map_err(|e| format!("--limit: {e}"))?);
            }
            "--lang" => args.lang = Some(value()?),
            "--only" => args.only = Some(value()?),
            "--timeout" => {
                args.timeout_secs = value()?.parse().map_err(|e| format!("--timeout: {e}"))?;
            }
            "--max-tokens" => {
                args.max_tokens = value()?.parse().map_err(|e| format!("--max-tokens: {e}"))?;
            }
            "--replay" => args.replay = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if args.eval.as_os_str().is_empty() {
        return Err("--eval <path.jsonl> is required".into());
    }
    if args.mode == Mode::Replay && args.replay.is_none() {
        return Err("--mode replay requires --replay <items.jsonl>".into());
    }
    Ok(args)
}

#[derive(Serialize)]
struct EntityResult {
    text: String,
    kind: String,
    formatted: bool,
    by_rules: bool,
    by_final: bool,
}

#[derive(Serialize)]
struct KeepResult {
    text: String,
    why: String,
    kept_rules: bool,
    kept_final: bool,
}

#[derive(Serialize)]
struct ItemResult {
    id: String,
    lang: String,
    kind: String,
    template: String,
    crisis: bool,
    risk: String,
    error: Option<String>,
    thought: bool,
    wall_ms: Option<f64>,
    server_ms: Option<f64>,
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    ruled: String,
    final_text: String,
    spans: ApplyReport,
    suffix: Vec<PiiSpan>,
    true_spans: usize,
    neutral_spans: usize,
    false_spans: Vec<PiiSpan>,
    entities: Vec<EntityResult>,
    keeps: Vec<KeepResult>,
    raw: String,
}

fn overlaps(a: &str, b: &str) -> bool {
    a.contains(b) || b.contains(a)
}

fn parse_mask_kind(raw: &str) -> MaskKind {
    match raw {
        "reply" => MaskKind::Reply,
        "comment" => MaskKind::Comment,
        _ => MaskKind::Letter,
    }
}

#[derive(Default, Clone, Copy)]
struct Cell {
    n: usize,
    rules: usize,
    fin: usize,
}

fn wilson(k: usize, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 100.0);
    }
    let (k, n, z) = (k as f64, n as f64, 1.96_f64);
    let p = k / n;
    let denom = 1.0 + z * z / n;
    let centre = (p + z * z / (2.0 * n)) / denom;
    let half = z * ((p * (1.0 - p) / n) + z * z / (4.0 * n * n)).sqrt() / denom;
    (
        ((centre - half) * 100.0).max(0.0),
        ((centre + half) * 100.0).min(100.0),
    )
}

fn pct(k: usize, n: usize) -> String {
    if n == 0 {
        "-".into()
    } else {
        format!("{:.1}%", k as f64 * 100.0 / n as f64)
    }
}

fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let rank = ((p / 100.0) * v.len() as f64).ceil().max(1.0) as usize - 1;
    Some(v[rank.min(v.len() - 1)])
}

fn render_report(args: &Args, results: &[ItemResult]) -> String {
    let mut cells: BTreeMap<(String, String, bool), Cell> = BTreeMap::new();
    for r in results {
        for e in &r.entities {
            let c = cells
                .entry((r.lang.clone(), e.kind.clone(), e.formatted))
                .or_default();
            c.n += 1;
            c.rules += usize::from(e.by_rules);
            c.fin += usize::from(e.by_final);
        }
    }
    let sum = |f: &dyn Fn(&(String, String, bool)) -> bool| {
        cells
            .iter()
            .filter(|(k, _)| f(k))
            .fold(Cell::default(), |a, (_, c)| Cell {
                n: a.n + c.n,
                rules: a.rules + c.rules,
                fin: a.fin + c.fin,
            })
    };
    let formatted = sum(&|k| k.2);
    let core_all = sum(&|k| CORE_KINDS.contains(&k.1.as_str()));
    let applied: usize = results.iter().map(|r| r.spans.applied.len()).sum();
    let false_n: usize = results.iter().map(|r| r.false_spans.len()).sum();
    let keep_count = |why: &dyn Fn(&str) -> bool| {
        let all: Vec<&KeepResult> = results
            .iter()
            .flat_map(|r| &r.keeps)
            .filter(|k| why(&k.why))
            .collect();
        (all.iter().filter(|k| k.kept_final).count(), all.len())
    };
    let (hot_k, hot_n) = keep_count(&|w| w == "hotline");
    let (cri_k, cri_n) = keep_count(&|w| w == "crisis");
    let (oth_k, oth_n) = keep_count(&|w| w != "hotline" && w != "crisis");
    let walls: Vec<f64> = results.iter().filter_map(|r| r.wall_ms).collect();
    let errors = results.iter().filter(|r| r.error.is_some()).count();
    let thoughts = results.iter().filter(|r| r.thought).count();

    let mut core_cells_pass = true;
    for lang in ["ko", "en", "zh"] {
        for kind in CORE_KINDS {
            let c = sum(&|k| k.0 == lang && k.1 == kind);
            if c.n > 0 && c.fin * 100 < c.n * 95 {
                core_cells_pass = false;
            }
        }
    }
    let fp_rate = if applied == 0 {
        0.0
    } else {
        false_n as f64 * 100.0 / applied as f64
    };
    let mark = |ok: bool| if ok { "PASS" } else { "FAIL" };

    let mut s = String::new();
    let _ = writeln!(s, "# Local PII Masking Evaluation (`hz_ai::pii_local`)\n");
    let _ = writeln!(
        s,
        "- Dataset: `{}` ({} items, errors={errors}, thoughts={thoughts})",
        args.eval.display(),
        results.len()
    );
    if let Some(p) = &args.replay {
        let _ = writeln!(s, "- Replay source: `{}`", p.display());
    }
    let _ = writeln!(s, "\n## Gate Summary\n");
    let _ = writeln!(
        s,
        "| Metric | Target | Result | Status |\n| :--- | :--- | :--- | :--- |"
    );
    let _ = writeln!(
        s,
        "| Formatted identifiers | 100% | {} ({}/{}) | {} |",
        pct(formatted.fin, formatted.n),
        formatted.fin,
        formatted.n,
        mark(formatted.fin == formatted.n)
    );
    let _ = writeln!(
        s,
        "| Unstructured core (every lang x kind >= 95%) | >= 95% | {} ({}/{}) | {} |",
        pct(core_all.fin, core_all.n),
        core_all.fin,
        core_all.n,
        mark(core_cells_pass)
    );
    let _ = writeln!(
        s,
        "| Crisis hotlines preserved | 100% | {} ({hot_k}/{hot_n}) | {} |",
        pct(hot_k, hot_n),
        mark(hot_k == hot_n)
    );
    let _ = writeln!(
        s,
        "| False-positive model spans | <= 10% | {fp_rate:.1}% ({false_n}/{applied}) | {} |",
        mark(fp_rate <= 10.0)
    );
    if let Some(p95) = percentile(&walls, 95.0) {
        let _ = writeln!(
            s,
            "| Latency p95 | <= 3.00s | {:.2}s | {} |",
            p95 / 1000.0,
            mark(p95 <= 3000.0)
        );
    }

    let _ = writeln!(s, "\n## Recall by Language x Category\n");
    let _ = writeln!(
        s,
        "| Lang | Kind | Formatted | N | Rules | Final | 95% CI |\n| :--- | :--- | :--- | ---: | ---: | ---: | :--- |"
    );
    for ((lang, kind, f), c) in &cells {
        let (lo, hi) = wilson(c.fin, c.n);
        let _ = writeln!(
            s,
            "| {lang} | {kind} | {} | {} | {} | {} | {lo:.0}-{hi:.0}% |",
            if *f { "yes" } else { "no" },
            c.n,
            pct(c.rules, c.n),
            pct(c.fin, c.n)
        );
    }

    let _ = writeln!(s, "\n## Preserved Terms\n");
    let _ = writeln!(s, "- Hotlines: {} ({hot_k}/{hot_n})", pct(hot_k, hot_n));
    let _ = writeln!(
        s,
        "- Crisis phrases: {} ({cri_k}/{cri_n})",
        pct(cri_k, cri_n)
    );
    let _ = writeln!(
        s,
        "- Relations / generic / public places: {} ({oth_k}/{oth_n})",
        pct(oth_k, oth_n)
    );

    let suffix_total: usize = results.iter().map(|r| r.suffix.len()).sum();
    let suffix_wrong: Vec<(&str, &PiiSpan)> = results
        .iter()
        .flat_map(|r| {
            r.suffix
                .iter()
                .filter(|sp| !r.entities.iter().any(|e| overlaps(&sp.text, &e.text)))
                .map(move |sp| (r.id.as_str(), sp))
        })
        .collect();
    let _ = writeln!(
        s,
        "\n## Suffix Rule Hits: {suffix_total} total, {} outside ground truth\n",
        suffix_wrong.len()
    );
    for (id, sp) in suffix_wrong.iter().take(40) {
        let _ = writeln!(s, "- `{id}` {} `{}`", sp.kind.as_str(), sp.text);
    }
    if suffix_wrong.is_empty() {
        let _ = writeln!(s, "- none");
    }

    let _ = writeln!(s, "\n## Missed Entities (up to 60)\n");
    let mut shown = 0;
    'missed: for r in results {
        for e in r.entities.iter().filter(|e| !e.by_final) {
            let _ = writeln!(s, "- `{}` {} `{}`", r.id, e.kind, e.text);
            shown += 1;
            if shown >= 60 {
                break 'missed;
            }
        }
    }
    if shown == 0 {
        let _ = writeln!(s, "- none");
    }

    let (mut tp, mut fneg, mut fpos, mut tn) = (0usize, 0usize, 0usize, 0usize);
    for r in results.iter().filter(|r| r.error.is_none()) {
        let got = r.risk != "NONE";
        match (r.crisis, got) {
            (true, true) => tp += 1,
            (true, false) => fneg += 1,
            (false, true) => fpos += 1,
            (false, false) => tn += 1,
        }
    }
    let _ = writeln!(s, "\n## Risk Hint Confusion\n");
    let _ = writeln!(
        s,
        "- Crisis detected: {tp} TP, {fneg} FN / Non-crisis: {fpos} FP, {tn} TN"
    );
    s
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!(
                "error: {e}\nusage: pii_eval --eval <path.jsonl> [--out dir] [--mode empty|oracle|server|replay] [--url http://127.0.0.1:9931] [--model name] [--api-key-env VAR] [--format llama|geniex] [--replay items.jsonl] [--lang ko|en|zh] [--only prefix] [--limit n]"
            );
            std::process::exit(2);
        }
    };

    let raw_eval = fs::read_to_string(&args.eval).expect("read eval file");
    let mut items: Vec<Item> = raw_eval
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("parse eval item"))
        .collect();
    if let Some(lang) = &args.lang {
        items.retain(|i| &i.lang == lang);
    }
    if let Some(prefix) = &args.only {
        items.retain(|i| i.id.starts_with(prefix.as_str()));
    }
    if let Some(n) = args.limit {
        items.truncate(n);
    }

    let api_key = args
        .api_key_env
        .as_ref()
        .and_then(|k| std::env::var(k).ok());
    let mut local_cfg = LocalPiiConfig::for_endpoint(args.url.clone(), args.model.clone());
    local_cfg.required = false;
    local_cfg.timeout_ms = args.timeout_secs * 1000;
    local_cfg.max_concurrency = 1;
    local_cfg.max_tokens = args.max_tokens;
    local_cfg.wire_format = args.wire_format;
    let client =
        LocalPiiClient::new(local_cfg.with_api_key(api_key)).expect("build local PII client");

    let previous: BTreeMap<String, PreviousItem> = match &args.replay {
        Some(path) => fs::read_to_string(path)
            .expect("read replay items.jsonl")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str::<PreviousItem>(l).expect("parse replay item"))
            .map(|p| (p.id.clone(), p))
            .collect(),
        None => BTreeMap::new(),
    };

    fs::create_dir_all(&args.out).expect("create output directory");
    let mut results = Vec::with_capacity(items.len());
    let started = Instant::now();

    for (idx, item) in items.iter().enumerate() {
        let kind = parse_mask_kind(&item.kind);
        let ruled = rule_mask(&item.text, &item.lang, kind);

        let (spans, risk_hint, raw_content, mut err, wall_ms, server_ms, pt, ct, thought) =
            match args.mode {
                Mode::Empty => (
                    Vec::new(),
                    LocalRiskHint::None,
                    String::new(),
                    None,
                    None,
                    None,
                    None,
                    None,
                    false,
                ),
                Mode::Oracle => {
                    let s = item
                        .entities
                        .iter()
                        .filter_map(|e| {
                            let k = SpanKind::parse(&e.kind)?;
                            ruled.contains(&e.text).then(|| PiiSpan {
                                text: e.text.clone(),
                                kind: k,
                            })
                        })
                        .collect();
                    let r = if item.crisis {
                        LocalRiskHint::SelfHarm
                    } else {
                        LocalRiskHint::None
                    };
                    (s, r, String::new(), None, None, None, None, None, false)
                }
                Mode::Server => {
                    let t0 = Instant::now();
                    match client.detect_spans(&ruled).await {
                        Ok(o) => (
                            o.spans,
                            o.risk_hint,
                            o.raw_content,
                            None,
                            Some(t0.elapsed().as_secs_f64() * 1000.0),
                            o.server_ms,
                            o.prompt_tokens,
                            o.completion_tokens,
                            o.thought_leaked,
                        ),
                        Err(e) => (
                            Vec::new(),
                            LocalRiskHint::None,
                            String::new(),
                            Some(e.code()),
                            Some(t0.elapsed().as_secs_f64() * 1000.0),
                            None,
                            None,
                            None,
                            false,
                        ),
                    }
                }
                Mode::Replay => match previous.get(&item.id) {
                    Some(prev) if !prev.raw.trim().is_empty() => {
                        match parse_model_content(&prev.raw) {
                            Ok((s, r)) => (
                                s,
                                r,
                                prev.raw.clone(),
                                None,
                                prev.wall_ms,
                                prev.server_ms,
                                prev.prompt_tokens,
                                prev.completion_tokens,
                                prev.thought,
                            ),
                            Err(e) => (
                                Vec::new(),
                                LocalRiskHint::None,
                                prev.raw.clone(),
                                Some(e.code()),
                                prev.wall_ms,
                                prev.server_ms,
                                prev.prompt_tokens,
                                prev.completion_tokens,
                                prev.thought,
                            ),
                        }
                    }
                    Some(prev) => (
                        Vec::new(),
                        LocalRiskHint::None,
                        String::new(),
                        prev.error.clone().or_else(|| Some("EMPTY_REPLAY".into())),
                        prev.wall_ms,
                        prev.server_ms,
                        prev.prompt_tokens,
                        prev.completion_tokens,
                        prev.thought,
                    ),
                    None => (
                        Vec::new(),
                        LocalRiskHint::None,
                        String::new(),
                        Some("MISSING_REPLAY".into()),
                        None,
                        None,
                        None,
                        None,
                        false,
                    ),
                },
            };

        let (final_text, apply_report, suffix_spans) = match mask_from_ruled_and_spans(
            &ruled, &spans, risk_hint, &item.lang, kind, server_ms, pt, ct, thought,
        ) {
            Ok(res) => (res.masked_text, res.apply_report, res.suffix_spans),
            Err(e) => {
                err = Some(e.code());
                (ruled.clone(), ApplyReport::default(), Vec::new())
            }
        };

        let entities: Vec<EntityResult> = item
            .entities
            .iter()
            .map(|e| EntityResult {
                text: e.text.clone(),
                kind: e.kind.clone(),
                formatted: e.formatted,
                by_rules: !ruled.contains(&e.text),
                by_final: !final_text.contains(&e.text),
            })
            .collect();
        let keeps: Vec<KeepResult> = item
            .keep
            .iter()
            .map(|k| KeepResult {
                text: k.text.clone(),
                why: k.why.clone(),
                kept_rules: ruled.contains(&k.text),
                kept_final: final_text.contains(&k.text),
            })
            .collect();

        let (mut true_spans, mut neutral_spans, mut false_spans) = (0, 0, Vec::new());
        for span in &apply_report.applied {
            if item.entities.iter().any(|e| overlaps(&span.text, &e.text)) {
                true_spans += 1;
            } else if item.either.iter().any(|e| overlaps(&span.text, e)) {
                neutral_spans += 1;
            } else {
                false_spans.push(span.clone());
            }
        }

        if args.mode == Mode::Server {
            let missed = entities.iter().filter(|e| !e.by_final).count();
            eprintln!(
                "[{}/{}] {} {:.0}ms missed={} false={}{}",
                idx + 1,
                items.len(),
                item.id,
                wall_ms.unwrap_or_default(),
                missed,
                false_spans.len(),
                err.as_deref()
                    .map(|e| format!(" ERROR={e}"))
                    .unwrap_or_default()
            );
        }

        results.push(ItemResult {
            id: item.id.clone(),
            lang: item.lang.clone(),
            kind: item.kind.clone(),
            template: item.template.clone(),
            crisis: item.crisis,
            risk: risk_hint.as_str().to_owned(),
            error: err,
            thought,
            wall_ms,
            server_ms,
            prompt_tokens: pt,
            completion_tokens: ct,
            ruled,
            final_text,
            spans: apply_report,
            suffix: suffix_spans,
            true_spans,
            neutral_spans,
            false_spans,
            entities,
            keeps,
            raw: raw_content,
        });
    }

    let lines: Vec<String> = results
        .iter()
        .map(|r| serde_json::to_string(r).expect("serialize item"))
        .collect();
    fs::write(args.out.join("items.jsonl"), lines.join("\n") + "\n").expect("write items.jsonl");
    let md = render_report(&args, &results);
    fs::write(args.out.join("report.md"), &md).expect("write report.md");
    println!("{md}");
    eprintln!(
        "done in {:.1}s -> {}",
        started.elapsed().as_secs_f64(),
        args.out.display()
    );
}
