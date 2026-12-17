use super::guard::{self, AGGREGATE_ALTERNATIVE};
use super::narrator::{deterministic_summary, llm_narrate, Finding, Narrative};
use super::plan::{signal_of_tool, Plan};
use super::planner::make_plan;
use super::prompts::PROMPT_VERSION;
use super::registry::execute;
use super::verifier::{verify_evidence, verify_narrative, VerificationReport};
use crate::config::{config, segment_label};
use crate::evidence::{Eligibility, Evidence, EvidenceRegistry, ToolResult, ToolStatus};
use crate::llm::{LlmBackend, LlmUsage};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEntry {
    pub state: String,
    pub status: String,
    pub detail: String,
    pub ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallSummary {
    pub tool: String,
    pub status: String,
    pub message: String,
    pub candidates: Vec<String>,
    pub latency_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScopeNote {
    pub segment: String,
    pub tool: String,
    pub eligibility: String,
    pub flags: Vec<String>,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunResult {
    pub run_id: String,
    pub question: String,
    pub created_at: String,
    pub outcome: String,
    pub message: String,
    pub plan: Option<Plan>,
    pub plan_source: String,
    pub plan_notes: Vec<String>,
    pub trace: Vec<TraceEntry>,
    pub tool_calls: Vec<ToolCallSummary>,
    #[serde(skip, default)]
    pub tool_results: Vec<ToolResult>,
    pub findings: Vec<Finding>,
    pub scope_notes: Vec<ScopeNote>,
    pub narrative: Narrative,
    pub narrative_source: String,
    pub verification: Option<VerificationReport>,
    pub llm_usage: LlmUsage,
    pub model: String,
    pub device: String,
    pub prompt_version: String,
    pub dataset_version: String,
    pub metric_version: String,
    pub latency_ms: f64,
    pub review_status: String,
    pub reviewer_note: String,
}

impl RunResult {
    pub fn all_evidence(&self) -> Vec<&Evidence> {
        let mut seen = BTreeSet::new();
        self.findings
            .iter()
            .flat_map(|f| f.evidence.iter())
            .filter(|e| seen.insert(e.evidence_id.clone()))
            .collect()
    }

    pub fn find_evidence(&self, id: &str) -> Option<&Evidence> {
        self.findings
            .iter()
            .flat_map(|f| f.evidence.iter())
            .chain(self.tool_results.iter().flat_map(|r| r.evidence.iter()))
            .find(|e| e.evidence_id == id)
    }
}

pub type SharedLlm = Arc<Mutex<Box<dyn LlmBackend>>>;

pub fn share(llm: Box<dyn LlmBackend>) -> SharedLlm {
    Arc::new(Mutex::new(llm))
}

pub fn tool_status_word(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::Ok => "ok",
        ToolStatus::InsufficientEvidence => "insufficient",
        ToolStatus::Error => "failed",
    }
}

pub struct Orchestrator {
    pub store: Arc<Store>,
    llm: Option<SharedLlm>,
    log_dir: Option<PathBuf>,
}

fn rank_metric(ranking: &str) -> Option<&'static str> {
    match ranking {
        "growth_desc" => Some("value_growth"),
        "external_share_desc" => Some("external_share"),
        "blue_ocean_score_desc" => Some("score"),
        _ => None,
    }
}

fn new_run_id() -> String {
    let now = chrono::Local::now();
    let nanos = now.timestamp_subsec_nanos() ^ std::process::id().rotate_left(13);
    format!("RUN-{}-{:04X}", now.format("%Y%m%d-%H%M%S"), nanos & 0xFFFF)
}

impl Orchestrator {
    pub fn new(store: Arc<Store>, llm: Option<SharedLlm>, log_dir: Option<PathBuf>) -> Self {
        Orchestrator { store, llm, log_dir }
    }

    pub fn with_backend(store: Arc<Store>, llm: Option<Box<dyn LlmBackend>>, log_dir: Option<PathBuf>) -> Self {
        Self::new(store, llm.map(share), log_dir)
    }

    pub fn has_llm(&self) -> bool {
        self.llm.is_some()
    }

    pub fn llm_identity(&self) -> (String, String) {
        match &self.llm {
            Some(l) => {
                let l = l.lock().unwrap();
                (l.model_id(), l.device())
            }
            None => ("none (deterministic)".into(), "n/a".into()),
        }
    }

    fn step(run: &mut RunResult, state: &str, status: &str, detail: String, t: Instant) {
        run.trace.push(TraceEntry {
            state: state.into(),
            status: status.into(),
            detail,
            ms: (t.elapsed().as_secs_f64() * 10000.0).round() / 10.0,
        });
    }

    pub fn run(&self, question: &str) -> RunResult {
        let t_start = Instant::now();
        let cfg = config();
        let usage_before = self.llm.as_ref().map(|l| l.lock().unwrap().usage()).unwrap_or_default();
        let model = self.llm.as_ref().map(|l| l.lock().unwrap().model_id()).unwrap_or("none (deterministic)".into());
        let mut run = RunResult {
            run_id: new_run_id(),
            question: question.to_string(),
            created_at: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
            outcome: "ERROR".into(),
            message: String::new(),
            plan: None,
            plan_source: String::new(),
            plan_notes: vec![],
            trace: vec![],
            tool_calls: vec![],
            tool_results: vec![],
            findings: vec![],
            scope_notes: vec![],
            narrative: Narrative::default(),
            narrative_source: "deterministic".into(),
            verification: None,
            llm_usage: LlmUsage::default(),
            model,
            device: String::new(),
            prompt_version: PROMPT_VERSION.into(),
            dataset_version: self.store.dataset_version.clone(),
            metric_version: cfg.metric_version.clone(),
            latency_ms: 0.0,
            review_status: "Draft".into(),
            reviewer_note: String::new(),
        };
        self.run_inner(&mut run, question, t_start);
        if let Some(l) = &self.llm {
            let l = l.lock().unwrap();
            run.llm_usage = l.usage().since(&usage_before);
            if run.llm_usage.calls > 0 {
                run.device = l.device();
            }
        }
        run.latency_ms = (t_start.elapsed().as_secs_f64() * 10000.0).round() / 10.0;
        self.log(&run);
        run
    }

    fn run_inner(&self, run: &mut RunResult, question: &str, t_start: Instant) {
        let cfg = config();
        let t = Instant::now();
        let decision = guard::check(question);
        if !decision.allowed {
            Self::step(run, "QUESTION", "refused", format!("Policy guard: {}", decision.category), t);
            run.outcome = "REFUSED".into();
            run.message = decision.message.clone();
            run.narrative = Narrative::message(&decision.message);
            return;
        }
        Self::step(run, "QUESTION", "ok", "Policy guard passed".into(), t);

        let t = Instant::now();
        let outcome = match &self.llm {
            Some(l) => {
                let mut guard = l.lock().unwrap();
                make_plan(question, Some(guard.as_mut()))
            }
            None => make_plan(question, None),
        };
        let plan = outcome.plan.clone();
        run.plan = Some(plan.clone());
        run.plan_source = outcome.source.clone();
        run.plan_notes = outcome.notes.clone();
        let mut detail = format!("{} via {}; tools={:?}", plan.intent, outcome.source, plan.tools);
        if !outcome.notes.is_empty() {
            detail.push_str(&format!(" | {}", outcome.notes.join("; ")));
        }
        Self::step(run, "INTENT & SCOPE", "ok", detail, t);
        Self::step(run, "PLAN VALIDATION", "ok", "Plan matches schema, allowlist and budget".into(), Instant::now());

        if plan.intent == "refuse" {
            run.outcome = "REFUSED".into();
            run.message = format!("{} {AGGREGATE_ALTERNATIVE}", plan.refusal_reason).trim().to_string();
            run.narrative = Narrative::message(&run.message);
            return;
        }
        if plan.intent == "clarify" {
            run.outcome = "CLARIFY".into();
            run.message = plan.clarification.clone();
            run.narrative = Narrative::message(&plan.clarification);
            return;
        }

        let mut registry = EvidenceRegistry::default();
        let results = self.execute_plan(run, &plan, &mut registry);
        if !results.is_empty() && results.iter().all(|r| r.status == ToolStatus::Error) {
            run.outcome = "ERROR".into();
            run.message = results.iter().map(|r| r.message.clone()).collect::<Vec<_>>().join("; ");
            run.narrative = Narrative::message(&run.message);
            return;
        }
        self.build_findings(run, &plan, &results);

        let t = Instant::now();
        let mut report = VerificationReport::default();
        let mut bad: BTreeSet<String> = BTreeSet::new();
        for ev in self.evidence_to_verify(run, &results) {
            let before = report.issues.len();
            verify_evidence(&ev, &self.store, &mut report);
            if report.issues.len() > before {
                bad.insert(ev.evidence_id.clone());
            }
        }
        if !bad.is_empty() {
            run.findings.retain(|f| !f.evidence.iter().any(|e| bad.contains(&e.evidence_id)));
        }
        Self::step(
            run,
            "EVIDENCE VERIFICATION",
            if report.ok() { "ok" } else { "issues" },
            format!(
                "{} metrics recomputed, {} independent checks, {} issue(s)",
                report.checked_metrics,
                report.independent_checks,
                report.issues.len()
            ),
            t,
        );

        if plan.intent == "opportunity_search" && run.findings.is_empty() {
            run.outcome = "NO_CANDIDATES".into();
            run.message = "No segment meets all requested criteria on the active dataset. Segments that are \
                           suppressed or lack evidence are not treated as zero."
                .into();
        } else {
            run.outcome = "ANSWERED".into();
            run.message = format!("{} result(s).", run.findings.len());
        }

        let t = Instant::now();
        run.narrative = deterministic_summary(&run.findings, &run.outcome, &run.message);
        let within_budget = t_start.elapsed().as_secs() < cfg.agent.time_budget_seconds;
        match (&self.llm, run.outcome.as_str(), plan.intent.as_str()) {
            (Some(l), "ANSWERED", "opportunity_search") if within_budget => {
                let result = {
                    let mut guard = l.lock().unwrap();
                    llm_narrate(guard.as_mut(), question, &run.findings)
                };
                match result {
                    Ok(narrative) => {
                        let mut nrep = VerificationReport::default();
                        verify_narrative(&narrative, &run.all_evidence(), &mut nrep);
                        report.narrative_checks += nrep.narrative_checks;
                        if nrep.ok() {
                            run.narrative = narrative;
                            run.narrative_source = "llm".into();
                            Self::step(run, "EXPLANATION", "ok", "LLM explanation passed claim checks".into(), t);
                        } else {
                            let n = nrep.issues.len();
                            report.issues.extend(nrep.issues.into_iter().map(|i| format!("narrative: {i}")));
                            Self::step(run, "EXPLANATION", "fallback",
                                       format!("LLM text rejected ({n} issue(s)); deterministic text used"), t);
                        }
                    }
                    Err(e) => Self::step(run, "EXPLANATION", "fallback", format!("{e}; deterministic text used"), t),
                }
            }
            (Some(_), "ANSWERED", "opportunity_search") => {
                Self::step(run, "EXPLANATION", "fallback", "Time budget reached; deterministic text used".into(), t)
            }
            _ => Self::step(run, "EXPLANATION", "ok", "Deterministic explanation".into(), t),
        }
        run.verification = Some(report);
        Self::step(run, "HUMAN REVIEW", "pending", "Brief saved as Draft; reviewer decision required".into(), Instant::now());
    }

    fn execute_plan(&self, run: &mut RunResult, plan: &Plan, registry: &mut EvidenceRegistry) -> Vec<ToolResult> {
        let cfg = config();
        let (budget, retries) = (cfg.agent.max_tool_calls, cfg.agent.max_tool_retries);
        let mut results = Vec::new();
        let mut calls = 0;
        'tools: for name in &plan.tools {
            let mut last: Option<ToolResult> = None;
            for attempt in 0..=retries {
                if calls >= budget {
                    Self::step(run, "TOOL EXECUTION", "stopped", "Tool-call budget exhausted".into(), Instant::now());
                    break 'tools;
                }
                let t = Instant::now();
                calls += 1;
                let res = execute(name, &self.store, registry, &plan.regions, &plan.categories, &plan.evidence_id);
                Self::step(
                    run,
                    "TOOL EXECUTION",
                    tool_status_word(res.status),
                    format!("{name}: {} ({} candidate(s))", res.message, res.candidates.len()),
                    t,
                );
                let done = res.status != ToolStatus::Error || attempt == retries || name == "inspect_evidence";
                last = Some(res);
                if done {
                    break;
                }
            }
            if let Some(res) = last {
                registry.add_result(&res);
                results.push(res);
            }
        }
        run.tool_calls = results
            .iter()
            .map(|r| ToolCallSummary {
                tool: r.tool.clone(),
                status: r.status.as_str().into(),
                message: r.message.clone(),
                candidates: r.candidates.clone(),
                latency_ms: (r.latency_ms * 10.0).round() / 10.0,
            })
            .collect();
        run.tool_results = results.clone();
        results
    }

    fn build_findings(&self, run: &mut RunResult, plan: &Plan, results: &[ToolResult]) {
        if plan.intent == "coverage" || plan.intent == "inspect_evidence" {
            for r in results {
                for e in &r.evidence {
                    let label = if e.region == "ALL" { "Dataset coverage".to_string() } else { segment_label(&e.region, &e.category) };
                    run.findings.push(Finding {
                        key: format!("{}{}", e.region, e.category),
                        label,
                        signals: vec![e.tool.clone()],
                        evidence: vec![e.clone()],
                    });
                }
            }
            return;
        }
        let det: Vec<&ToolResult> = results
            .iter()
            .filter(|r| signal_of_tool(&r.tool).is_some() && r.status != ToolStatus::Error)
            .collect();
        if det.is_empty() {
            return;
        }
        let per_tool: Vec<(String, BTreeMap<(String, String), &Evidence>)> = det
            .iter()
            .map(|r| {
                let m = r.candidate_evidence().into_iter().map(|e| ((e.region.clone(), e.category.clone()), e)).collect();
                (r.tool.clone(), m)
            })
            .collect();
        let sets: Vec<BTreeSet<(String, String)>> = per_tool.iter().map(|(_, m)| m.keys().cloned().collect()).collect();
        let chosen: BTreeSet<(String, String)> = if plan.combine == "union" {
            sets.iter().flatten().cloned().collect()
        } else {
            sets.iter().skip(1).fold(sets[0].clone(), |acc, s| acc.intersection(s).cloned().collect())
        };
        let lead_order: BTreeMap<(String, String), usize> = det[0]
            .candidate_evidence()
            .iter()
            .enumerate()
            .map(|(i, e)| ((e.region.clone(), e.category.clone()), i))
            .collect();
        let metric = rank_metric(&plan.ranking);
        let score = |seg: &(String, String)| -> Option<f64> {
            let metric = metric?;
            per_tool
                .iter()
                .filter_map(|(_, m)| m.get(seg).and_then(|e| e.value(metric)))
                .fold(None, |acc: Option<f64>, v| Some(acc.map_or(v, |a| a.max(v))))
        };
        let mut ordered: Vec<(String, String)> = chosen.into_iter().collect();
        ordered.sort_by(|a, b| match (score(a), score(b)) {
            (Some(x), Some(y)) => y.partial_cmp(&x).unwrap().then(a.cmp(b)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => lead_order.get(a).unwrap_or(&999).cmp(lead_order.get(b).unwrap_or(&999)).then(a.cmp(b)),
        });
        for seg in ordered.into_iter().take(plan.top_k) {
            let evs: Vec<Evidence> = per_tool.iter().filter_map(|(_, m)| m.get(&seg).map(|e| (*e).clone())).collect();
            run.findings.push(Finding {
                key: format!("{}{}", seg.0, seg.1),
                label: segment_label(&seg.0, &seg.1),
                signals: evs.iter().map(|e| e.tool.clone()).collect(),
                evidence: evs,
            });
        }
        if !plan.regions.is_empty() && !plan.categories.is_empty() && plan.regions.len() * plan.categories.len() <= 6 {
            for r in &det {
                for e in r.evidence.iter().filter(|e| !e.candidate) {
                    run.scope_notes.push(ScopeNote {
                        segment: segment_label(&e.region, &e.category),
                        tool: r.tool.clone(),
                        eligibility: e.eligibility.as_str().into(),
                        flags: e.quality_flags.clone(),
                        reasons: e.reasons.clone(),
                    });
                }
            }
        }
    }

    fn evidence_to_verify(&self, run: &RunResult, results: &[ToolResult]) -> Vec<Evidence> {
        let mut out: Vec<Evidence> = run.all_evidence().into_iter().cloned().collect();
        let ids: BTreeSet<String> = out.iter().map(|e| e.evidence_id.clone()).collect();
        for r in results {
            out.extend(
                r.evidence
                    .iter()
                    .filter(|e| e.eligibility == Eligibility::Suppressed && !ids.contains(&e.evidence_id))
                    .cloned(),
            );
        }
        out
    }

    fn log(&self, run: &RunResult) {
        let Some(dir) = &self.log_dir else { return };
        if std::fs::create_dir_all(dir).is_ok() {
            if let Ok(text) = serde_json::to_string_pretty(run) {
                let _ = std::fs::write(dir.join(format!("{}.json", run.run_id)), text);
            }
        }
    }
}
