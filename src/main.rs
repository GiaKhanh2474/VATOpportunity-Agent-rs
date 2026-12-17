use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use vatopp::agent::orchestrator::{share, Orchestrator};
use vatopp::agent::planner::make_plan;
use vatopp::config::{default_dataset, root};
use vatopp::llm::ollama::{LlmConfig, OllamaClient};
use vatopp::llm::{load_backend, load_dotenv, LlmBackend};
use vatopp::report::{brief_context, brief_docx, findings_context};
use vatopp::store::Store;
use vatopp::{eval, generator, web};

#[derive(Parser)]
#[command(name = "vatopp", version, about = "VATOpportunity Agent: evidence-grounded opportunity discovery on synthetic VAT data")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    Generate {
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    Qa {
        #[arg(long)]
        file: Option<PathBuf>,
    },
    Ask {
        question: String,
        #[arg(long)]
        no_llm: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        report: Option<PathBuf>,
    },
    Serve {
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        #[arg(long, default_value_t = 8501)]
        port: u16,
    },
    Bench {
        #[arg(long)]
        llm: bool,
        #[arg(long)]
        device: Option<String>,
    },
    LlmCheck {
        #[arg(long, default_value = "Which categories in Region C show persistent growth and high external sourcing?")]
        question: String,
    },
}

fn load_store(file: Option<PathBuf>) -> Result<Store> {
    let path = file.unwrap_or_else(default_dataset);
    if !path.exists() {
        bail!("{} not found. Run `vatopp generate --seed 42` first.", path.display());
    }
    Store::from_csv(&path).map_err(|e| anyhow::anyhow!("{e}"))
}

fn cmd_generate(seed: u64, out: Option<PathBuf>) -> Result<()> {
    let out_dir = out.unwrap_or_else(|| root().join("data"));
    let t = Instant::now();
    let res = generator::run(&root().join("data").join("scenarios.yaml"), &out_dir, seed)?;
    println!("rows      {}", res.manifest.rows);
    println!("period    {} to {}", res.manifest.period[0], res.manifest.period[1]);
    println!("sha256    {}", res.manifest.sha256);
    println!("truth     {} labelled cases", res.truth.cases.len());
    println!("written   {}", res.csv_path.display());
    println!("took      {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}

fn cmd_qa(file: Option<PathBuf>) -> Result<()> {
    let store = load_store(file)?;
    println!("{}", serde_json::to_string_pretty(&web::state::qa_value(&store.qa))?);
    Ok(())
}

fn cmd_ask(question: &str, no_llm: bool, as_json: bool, report: Option<PathBuf>) -> Result<()> {
    let store = Arc::new(load_store(None)?);
    let (backend, status) = if no_llm {
        (None, "deterministic planner (--no-llm)".to_string())
    } else {
        let l = load_backend();
        (l.backend, l.status)
    };
    eprintln!("LLM: {status}");
    let orch = Orchestrator::with_backend(store, backend, Some(root().join("runs")));
    let run = orch.run(question);
    if as_json {
        println!("{}", serde_json::to_string_pretty(&run)?);
    } else {
        println!(
            "Outcome   {}  ({:.0} ms, plan: {}, explanation: {})",
            run.outcome, run.latency_ms, run.plan_source, run.narrative_source
        );
        if let Some(p) = &run.plan {
            println!("Tools     {}", p.tools.join(", "));
        }
        for t in &run.trace {
            println!("  [{:<8}] {:<22} {}", t.status, t.state, t.detail);
        }
        println!();
        println!("{}", run.narrative.summary);
        for f in &run.narrative.findings {
            println!("  - {} [{}]", f.interpretation, f.evidence_ids.join(", "));
        }
        for f in &run.findings {
            println!("  * {} · {}", f.label, f.signals.join(" + "));
        }
        if let Some(v) = &run.verification {
            let issues = if v.issues.is_empty() { "none".to_string() } else { v.issues.join("; ") };
            println!(
                "Verification: {} metrics, {} independent checks, {} narrative checks, issues: {issues}",
                v.checked_metrics, v.independent_checks, v.narrative_checks
            );
            if !v.narrative_issues.is_empty() {
                println!("LLM explanation rejected by the claim check: {}", v.narrative_issues.join("; "));
            }
        }
        if run.llm_usage.calls > 0 {
            println!(
                "LLM usage: {} calls, {} in / {} out tokens, model {} on {}",
                run.llm_usage.calls, run.llm_usage.input_tokens, run.llm_usage.output_tokens, run.model, run.device
            );
        }
    }
    if let Some(path) = report {
        let is_docx = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("docx"));
        if is_docx {
            std::fs::write(&path, brief_docx(&run, None)?)?;
        } else {
            let ctx = json!({"run": &run, "b": brief_context(&run, None), "findings": findings_context(&run)});
            let html = web::templates::render("report_export.html", &ctx).map_err(|e| anyhow::anyhow!("{e:#}"))?;
            std::fs::write(&path, html)?;
        }
        eprintln!("Report written to {}", path.display());
    }
    Ok(())
}

fn cmd_bench(with_llm: bool, device: Option<String>) -> Result<()> {
    let store = Arc::new(load_store(None)?);
    let cases = eval::load_cases()?;
    let mut report = eval::new_report(&store)?;
    eprintln!("Deterministic planner (Quick mode)");
    let quick = eval::run_mode(store.clone(), &cases, None, true);
    report.modes.push(("deterministic planner (Quick mode)".into(), quick));
    if with_llm {
        let mut cfg = LlmConfig::load();
        if let Some(d) = device {
            cfg.device = d;
        }
        let client = OllamaClient::new(cfg);
        if client.available() {
            let t = Instant::now();
            client.warmup().map_err(|e| anyhow::anyhow!("warmup failed: {e}"))?;
            eprintln!("Warmup {:.1} s", t.elapsed().as_secs_f64());
            let name = format!("local LLM {} ({}, Thorough mode)", client.model_id(), client.device_label());
            eprintln!("{name}");
            let llm = share(Box::new(client));
            report.modes.push((name, eval::run_mode(store.clone(), &cases, Some(llm), true)));
        } else {
            report.baselines.push(("Local LLM agent".into(), "not run: Ollama not reachable.".into()));
        }
    }
    let dir = eval::save(&report)?;
    println!("{}", eval::markdown(&report));
    eprintln!("Saved {}", dir.display());
    Ok(())
}

fn cmd_llm_check(question: &str) -> Result<()> {
    let mut client = OllamaClient::new(LlmConfig::load());
    let status = client.status();
    println!("{}", serde_json::to_string_pretty(&status)?);
    if !(status.server_up && status.model_installed) {
        bail!("Ollama is not ready at {} with model {}", status.host, status.model);
    }
    let t = Instant::now();
    client.warmup().map_err(|e| anyhow::anyhow!("warmup failed: {e}"))?;
    println!("warmup    {:.1} s", t.elapsed().as_secs_f64());
    if let Some(l) = client.loaded() {
        println!("placement {} GB loaded, {} GB in VRAM ({}% on GPU)", l.size_gb, l.vram_gb, l.gpu_share_pct);
    }
    let t = Instant::now();
    let out = make_plan(question, Some(&mut client as &mut dyn LlmBackend));
    println!("plan      {:.1} s via {}", t.elapsed().as_secs_f64(), out.source);
    println!("{}", serde_json::to_string_pretty(&out.plan)?);
    for e in &out.errors {
        println!("error     {e}");
    }
    let u = client.usage();
    if let Some(tps) = u.tokens_per_second.last() {
        println!("speed     {tps:.1} tokens/s, {} in / {} out tokens", u.input_tokens, u.output_tokens);
    }
    Ok(())
}

fn main() -> Result<()> {
    load_dotenv(&root());
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Generate { seed, out }) => cmd_generate(seed, out),
        Some(Command::Qa { file }) => cmd_qa(file),
        Some(Command::Ask { question, no_llm, json, report }) => cmd_ask(&question, no_llm, json, report),
        Some(Command::Serve { host, port }) => web::serve(&host, port).context("server stopped"),
        Some(Command::Bench { llm, device }) => cmd_bench(llm, device),
        Some(Command::LlmCheck { question }) => cmd_llm_check(&question),
        None => {
            let port = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8501);
            web::serve("127.0.0.1", port).context("server stopped")
        }
    }
}
