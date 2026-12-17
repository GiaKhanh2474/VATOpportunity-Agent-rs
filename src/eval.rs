use crate::agent::orchestrator::{Orchestrator, RunResult, SharedLlm};
use crate::config::{config, root};
use crate::engines::{blue_ocean, emerging, seasonal, untapped};
use crate::evidence::ToolResult;
use crate::generator::load_truth;
use crate::store::Store;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

#[derive(Debug, Clone, Deserialize)]
pub struct Case {
    pub id: String,
    pub question: String,
    pub outcome: String,
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub must_include: Vec<String>,
    #[serde(default)]
    pub must_exclude: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Cases {
    pub tasks: Vec<Case>,
    pub adverse: Vec<Case>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetectorScore {
    pub label: String,
    pub predicted: Vec<String>,
    pub true_positives: Vec<String>,
    pub false_positives: Vec<String>,
    pub missed: Vec<String>,
    pub precision: Option<f64>,
    pub recall: Option<f64>,
    pub f1: f64,
    pub negative_controls: usize,
    pub negative_controls_rejected: usize,
    pub by_split: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskScore {
    pub id: String,
    pub question: String,
    pub expected: String,
    pub outcome: String,
    pub found: Vec<String>,
    pub outcome_ok: bool,
    pub include_ok: bool,
    pub exclude_ok: bool,
    pub plan_ok: Option<bool>,
    pub plan_source: String,
    pub tools: Vec<String>,
    pub evidence_fidelity: Option<bool>,
    pub narrative_source: String,
    pub narrative_rejected: bool,
    pub latency_ms: f64,
    pub llm_calls: usize,
    pub passed: bool,
    pub grounded: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModeReport {
    pub summary: Value,
    pub tasks: Vec<TaskScore>,
    pub adverse: Vec<TaskScore>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BenchReport {
    pub created_at: String,
    pub dataset_version: String,
    pub metric_version: String,
    pub detectors: Vec<(String, DetectorScore)>,
    pub modes: Vec<(String, ModeReport)>,
    pub baselines: Vec<(String, String)>,
}

pub fn load_cases() -> Result<Cases> {
    let path = root().join("eval").join("questions.yaml");
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    Ok(serde_yaml::from_str(&text)?)
}

fn detector_result(key: &str, store: &Store) -> ToolResult {
    match key {
        "emerging" => emerging::detect_emerging(store, &[], &[], None),
        "untapped" => untapped::detect_untapped(store, &[], &[], None),
        "seasonal" => seasonal::detect_seasonal(store, &[], &[], None),
        _ => blue_ocean::rank_blue_ocean(store, &[], &[], None),
    }
}

pub fn detector_scores(store: &Store) -> Result<Vec<(String, DetectorScore)>> {
    let truth = load_truth(&root().join("data").join("truth_manifest.json"))?;
    let mut out = Vec::new();
    for (key, _, label) in crate::web::state::SIGNALS {
        let res = detector_result(key, store);
        let predicted: BTreeSet<String> =
            res.candidate_evidence().iter().map(|e| format!("{}{}", e.region, e.category)).collect();
        let cases: Vec<_> = truth.cases.iter().filter(|c| c.signal_type == key).collect();
        let positives: BTreeSet<String> =
            cases.iter().filter(|c| c.expected).map(|c| format!("{}{}", c.region, c.category)).collect();
        let negatives: BTreeSet<String> =
            cases.iter().filter(|c| !c.expected).map(|c| format!("{}{}", c.region, c.category)).collect();
        let tp: BTreeSet<String> = predicted.intersection(&positives).cloned().collect();
        let precision = (!predicted.is_empty()).then(|| tp.len() as f64 / predicted.len() as f64);
        let recall = (!positives.is_empty()).then(|| tp.len() as f64 / positives.len() as f64);
        let f1 = match (precision, recall) {
            (Some(p), Some(r)) if p > 0.0 && r > 0.0 => 2.0 * p * r / (p + r),
            _ => 0.0,
        };
        let mut by_split = serde_json::Map::new();
        for split in ["dev", "holdout"] {
            let pos: BTreeSet<String> = cases
                .iter()
                .filter(|c| c.expected && c.split == split)
                .map(|c| format!("{}{}", c.region, c.category))
                .collect();
            let found = pos.intersection(&predicted).count();
            by_split.insert(split.into(), json!({"positives": pos.len(), "found": found}));
        }
        out.push((
            key.to_string(),
            DetectorScore {
                label: label.to_string(),
                predicted: predicted.iter().cloned().collect(),
                true_positives: tp.iter().cloned().collect(),
                false_positives: predicted.difference(&positives).cloned().collect(),
                missed: positives.difference(&predicted).cloned().collect(),
                precision,
                recall,
                f1: (f1 * 1000.0).round() / 1000.0,
                negative_controls: negatives.len(),
                negative_controls_rejected: negatives.difference(&predicted).count(),
                by_split: Value::Object(by_split),
            },
        ));
    }
    Ok(out)
}

pub fn score_task(case: &Case, run: &RunResult) -> TaskScore {
    let found: Vec<String> = run.findings.iter().map(|f| f.key.clone()).collect();
    let outcome_ok = if case.outcome == "ERROR_OR_NO_CANDIDATES" {
        ["ERROR", "NO_CANDIDATES", "CLARIFY"].contains(&run.outcome.as_str())
    } else {
        run.outcome == case.outcome
    };
    let include_ok = case.must_include.iter().all(|k| found.contains(k));
    let exclude_ok = !case.must_exclude.iter().any(|k| found.contains(k));
    let mut tools: Vec<String> = run.plan.as_ref().map(|p| p.tools.clone()).unwrap_or_default();
    tools.sort();
    let plan_ok = case.tools.as_ref().map(|t| {
        let mut t = t.clone();
        t.sort();
        t == tools
    });
    let evidence_fidelity = (run.outcome == "ANSWERED")
        .then(|| run.verification.as_ref().map(|v| v.ok() && v.issues.is_empty()).unwrap_or(false));
    let grounded = run.trace.iter().any(|s| {
        s.detail.contains("grounded")
            || s.detail.contains("keyword plan used")
            || s.detail.contains("asking for clarification")
    });
    TaskScore {
        id: case.id.clone(),
        question: case.question.clone(),
        expected: case.outcome.clone(),
        outcome: run.outcome.clone(),
        found,
        outcome_ok,
        include_ok,
        exclude_ok,
        plan_ok,
        plan_source: run.plan_source.clone(),
        tools,
        evidence_fidelity,
        narrative_source: run.narrative_source.clone(),
        narrative_rejected: run.verification.as_ref().is_some_and(|v| !v.narrative_issues.is_empty()),
        latency_ms: (run.latency_ms * 10.0).round() / 10.0,
        llm_calls: run.llm_usage.calls as usize,
        passed: outcome_ok && include_ok && exclude_ok,
        grounded,
    }
}

fn ratio(n: usize, d: usize) -> String {
    format!("{n}/{d}")
}

pub fn run_mode(store: Arc<Store>, cases: &Cases, llm: Option<SharedLlm>, progress: bool) -> ModeReport {
    let orch = Orchestrator::new(store, llm, None);
    let score = |c: &Case| {
        let s = score_task(c, &orch.run(&c.question));
        if progress {
            eprintln!(
                "  {} {:<6} {:<14} {:>8.0} ms  {}",
                if s.passed { "PASS" } else { "FAIL" },
                s.id,
                s.outcome,
                s.latency_ms,
                s.plan_source
            );
        }
        s
    };
    let tasks: Vec<TaskScore> = cases.tasks.iter().map(score).collect();
    let adverse: Vec<TaskScore> = cases.adverse.iter().map(score).collect();
    let all: Vec<&TaskScore> = tasks.iter().chain(adverse.iter()).collect();
    let answered: Vec<bool> = all.iter().filter_map(|r| r.evidence_fidelity).collect();
    let plans: Vec<bool> = tasks.iter().filter_map(|r| r.plan_ok).collect();
    let mut lat: Vec<f64> = all.iter().map(|r| r.latency_ms).collect();
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = if lat.is_empty() {
        0.0
    } else if lat.len() % 2 == 1 {
        lat[lat.len() / 2]
    } else {
        (lat[lat.len() / 2 - 1] + lat[lat.len() / 2]) / 2.0
    };
    let is_llm = |r: &&&TaskScore| r.plan_source == "llm" || r.plan_source == "llm_corrected";
    let summary = json!({
        "task_completion": ratio(tasks.iter().filter(|r| r.passed).count(), tasks.len()),
        "plan_correct": ratio(plans.iter().filter(|p| **p).count(), plans.len()),
        "adverse_handled": ratio(adverse.iter().filter(|r| r.passed).count(), adverse.len()),
        "evidence_fidelity": ratio(answered.iter().filter(|a| **a).count(), answered.len()),
        "llm_plans_used": all.iter().filter(is_llm).count(),
        "llm_narratives_used": all.iter().filter(|r| r.narrative_source == "llm").count(),
        "llm_narratives_rejected": all.iter().filter(|r| r.narrative_rejected).count(),
        "llm_plans_corrected_by_grounding": all.iter().filter(is_llm).filter(|r| r.grounded).count(),
        "median_latency_ms": (median * 10.0).round() / 10.0,
        "max_latency_ms": lat.last().copied().unwrap_or(0.0),
    });
    ModeReport { summary, tasks, adverse }
}

pub fn markdown(report: &BenchReport) -> String {
    let mut lines = vec![
        format!("# Benchmark results ({})", report.created_at),
        String::new(),
        format!(
            "Dataset `{}` · metric version `{}`. Synthetic data with injected patterns; labels in \
             `data/truth_manifest.json` were fixed before the thresholds were evaluated.",
            report.dataset_version, report.metric_version
        ),
        String::new(),
        "## Detector quality against labelled patterns".into(),
        String::new(),
        "| Signal | Precision | Recall | F1 | Negative controls rejected | Unlabelled candidates |".into(),
        "|---|---|---|---|---|---|".into(),
    ];
    let f2 = |v: Option<f64>| v.map(|x| format!("{x:.2}")).unwrap_or_else(|| "n/a".into());
    for (_, v) in &report.detectors {
        let fp = if v.false_positives.is_empty() { "—".to_string() } else { v.false_positives.join(", ") };
        lines.push(format!(
            "| {} | {} | {} | {:.2} | {}/{} | {} |",
            v.label,
            f2(v.precision),
            f2(v.recall),
            v.f1,
            v.negative_controls_rejected,
            v.negative_controls,
            fp
        ));
    }
    lines.push(String::new());
    lines.push("Unlabelled candidates are counted as false positives (strict).".into());
    lines.push(String::new());
    for (name, mode) in &report.modes {
        let s = &mode.summary;
        let g = |k: &str| match &s[k] {
            Value::String(x) => x.clone(),
            other => other.to_string(),
        };
        lines.extend([
            format!("## Agent: {name}"),
            String::new(),
            format!("- Task completion: **{}**", g("task_completion")),
            format!("- Plan correctness: **{}**", g("plan_correct")),
            format!("- Adverse cases handled: **{}**", g("adverse_handled")),
            format!(
                "- Evidence fidelity (answered runs whose evidence passed verification): **{}**",
                g("evidence_fidelity")
            ),
            format!(
                "- Plans produced by the local LLM: {}; LLM plans changed by deterministic scope grounding: {}",
                g("llm_plans_used"),
                g("llm_plans_corrected_by_grounding")
            ),
            format!(
                "- Explanations drafted by the local LLM and accepted: {}; rejected by the claim check and replaced \
                 by code-generated text: {}",
                g("llm_narratives_used"),
                g("llm_narratives_rejected")
            ),
            format!("- Latency: median {} ms, max {} ms", g("median_latency_ms"), g("max_latency_ms")),
            String::new(),
            "| Case | Expected | Outcome | Pass | Plan | Tools | Found |".into(),
            "|---|---|---|---|---|---|---|".into(),
        ]);
        for r in mode.tasks.iter().chain(mode.adverse.iter()) {
            let plan = match r.plan_ok {
                None => "—",
                Some(true) => "✓",
                Some(false) => "✗",
            };
            let src = if r.plan_source.is_empty() { "guard" } else { &r.plan_source };
            lines.push(format!(
                "| {} | {} | {} | {} | {plan} ({src}) | {} | {} |",
                r.id,
                r.expected,
                r.outcome,
                if r.passed { "✓" } else { "✗" },
                r.tools.join(", "),
                r.found.join(", ")
            ));
        }
        lines.push(String::new());
    }
    lines.push("## Baselines".into());
    lines.push(String::new());
    for (k, v) in &report.baselines {
        lines.push(format!("- **{k}**: {v}"));
    }
    lines.join("\n") + "\n"
}

pub fn new_report(store: &Store) -> Result<BenchReport> {
    Ok(BenchReport {
        created_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        dataset_version: store.dataset_version.clone(),
        metric_version: config().metric_version.clone(),
        detectors: detector_scores(store)?,
        modes: vec![],
        baselines: vec![
            (
                "Rules dashboard (detectors run directly, no agent)".into(),
                "scored in the detector table above.".into(),
            ),
            ("Direct LLM over an aggregate table (no tools)".into(), "not run in this report.".into()),
        ],
    })
}

pub fn save(report: &BenchReport) -> Result<std::path::PathBuf> {
    let dir = root().join("eval").join("results");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("latest.json"), serde_json::to_string_pretty(report)?)?;
    std::fs::write(dir.join("latest.md"), markdown(report))?;
    Ok(dir)
}
