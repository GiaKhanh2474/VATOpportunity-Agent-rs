use super::plan::{self, default_ranking, Plan};
use super::prompts::{planner_correction, planner_system, planner_user};
use crate::config::{config, taxonomy};
use crate::llm::{LlmBackend, LlmError};
use regex::Regex;
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::OnceLock;

const SIGNALS: [(&str, &str); 4] = [
    ("detect_emerging", r"\b(emerging|grow(th|ing)?|rising|increas\w*|year[- ]on[- ]year|yoy|persistent|sustained)\b"),
    (
        "detect_untapped",
        r"\b(untapped|external(ly)? sourc\w*|sourc(ing|ed)|outside (the|its|their) (own )?region|import\w*|from other regions?|other regions'? sellers|local suppl\w*|supply gap|underserved|rel(y|ies|iant) on (outside|external|other)\w*)\b",
    ),
    ("detect_seasonal", r"\b(season\w*|peaks?|recurr\w*|month[- ]of[- ]year|holiday|calendar)\b"),
    ("rank_blue_ocean", r"\b(blue[- ]?ocean|supplier density|few suppliers|low competition|crowded|uncontested)\b"),
];

pub const PLAN_MAX_TOKENS: u32 = 380;

#[derive(Debug, Clone, Serialize)]
pub struct PlanOutcome {
    pub plan: Plan,
    pub source: String,
    pub errors: Vec<String>,
    pub notes: Vec<String>,
}

struct Rx {
    signals: Vec<(&'static str, Regex)>,
    region: Regex,
    category: Regex,
    evidence: Regex,
    coverage: Regex,
    emerging_explicit: Regex,
    union: Regex,
    top: Regex,
    sensitivity: Regex,
}

fn rx() -> &'static Rx {
    static R: OnceLock<Rx> = OnceLock::new();
    R.get_or_init(|| Rx {
        signals: SIGNALS.iter().map(|(t, p)| (*t, Regex::new(&format!("(?i){p}")).unwrap())).collect(),
        region: Regex::new(r"(?i)\bregions?\s+([a-f])\b").unwrap(),
        category: Regex::new(r"(?i)\bcategor(?:y|ies)\s+([a-z])\b").unwrap(),
        evidence: Regex::new(r"EV-[A-Z]{3}-(?:[A-Z]{2}|ALLALL)-[0-9A-F]{6}").unwrap(),
        coverage: Regex::new(r"(?i)\b(coverage|data quality|dataset|how many (rows|records|segments)|excluded)\b").unwrap(),
        emerging_explicit: Regex::new(r"(?i)\b(emerging|persistent|sustained|year[- ]on[- ]year|yoy)\b").unwrap(),
        union: Regex::new(r"(?i)\b(or|any of|either)\b").unwrap(),
        top: Regex::new(r"(?i)\btop\s+(\d{1,2})\b").unwrap(),
        sensitivity: Regex::new(r"(?i)\b(weights?|sensitiv\w*|robust\w*)\b").unwrap(),
    })
}

pub fn evidence_id_in(text: &str) -> Option<String> {
    rx().evidence.find(text).map(|m| m.as_str().to_string())
}

pub fn fallback_plan(question: &str) -> Plan {
    let r = rx();
    let (regions, cats) = fallback_scope(question);
    if let Some(id) = evidence_id_in(question) {
        let mut p = Plan::new("inspect_evidence").with_tools(&["inspect_evidence"]);
        p.evidence_id = id;
        return p;
    }
    let mut tools: Vec<&str> = r.signals.iter().filter(|(_, re)| re.is_match(question)).map(|(t, _)| *t).collect();
    if r.coverage.is_match(question) && tools.is_empty() {
        let mut p = Plan::new("coverage").with_tools(&["get_coverage"]);
        p.regions = regions.into_iter().collect();
        p.categories = cats.into_iter().collect();
        return p;
    }
    if tools.contains(&"rank_blue_ocean") && tools.contains(&"detect_emerging") && !r.emerging_explicit.is_match(question) {
        tools.retain(|t| *t != "detect_emerging");
    }
    if tools.is_empty() {
        let mut p = Plan::new("clarify");
        p.clarification = "Which signal should I screen for: emerging growth, external sourcing (untapped), seasonal \
                           peaks or blue-ocean candidates? You can also name a region (A–F) or a category code."
            .into();
        return p;
    }
    let mut p = Plan::new("opportunity_search").with_tools(&tools);
    p.combine = if tools.len() > 1 && r.union.is_match(question) { "union" } else { "intersection" }.into();
    if let Some(c) = r.top.captures(question) {
        p.top_k = c[1].parse::<usize>().unwrap_or(5).clamp(1, 10);
    }
    if regions.is_empty() {
        p.assumptions.push("No region named: all regions screened.".into());
    }
    if cats.is_empty() {
        p.assumptions.push("No category named: all categories screened.".into());
    }
    p.assumptions.push("Period: latest 12 complete months versus the preceding 12 (default).".into());
    if tools.len() > 1 {
        p.assumptions.push(format!("Signals combined by {}.", p.combine));
    }
    p.ranking = default_ranking(tools[0]).into();
    p.include_sensitivity = r.sensitivity.is_match(question);
    p.regions = regions.into_iter().collect();
    p.categories = cats.into_iter().collect();
    p
}

fn complete(mut p: Plan) -> Plan {
    if p.ranking == "default" {
        if let Some(t) = p.detection_tools().first() {
            p.ranking = default_ranking(t).into();
        }
    }
    if p.intent == "opportunity_search" {
        if p.regions.is_empty() {
            p.assumptions.push("No region named: all regions screened.".into());
        }
        if p.categories.is_empty() {
            p.assumptions.push("No category named: all categories screened.".into());
        }
        p.assumptions.push("Period: latest 12 complete months versus the preceding 12 (default).".into());
        if p.tools.len() > 1 {
            p.assumptions.push(format!("Signals combined by {}.", p.combine));
        }
    }
    p
}

fn llm_attempt(llm: &mut dyn LlmBackend, user: &str) -> Result<Result<Plan, Vec<String>>, LlmError> {
    let raw = llm.structured(&planner_system(), user, &plan::json_schema(), PLAN_MAX_TOKENS)?;
    Ok(plan::from_json(&raw).map(complete))
}

fn question_scope(question: &str) -> (Vec<String>, Vec<String>) {
    let p = fallback_scope(question);
    (p.0.into_iter().collect(), p.1.into_iter().collect())
}

fn fallback_scope(question: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let r = rx();
    let tax = taxonomy();
    let low = question.to_lowercase();
    let regions: BTreeSet<String> = r.region.captures_iter(question).map(|c| c[1].to_uppercase()).collect();
    let mut cats: BTreeSet<String> = r
        .category
        .captures_iter(question)
        .map(|c| c[1].to_uppercase())
        .filter(|c| tax.categories.contains_key(c))
        .collect();
    for (code, c) in &tax.categories {
        if low.contains(&c.name.to_lowercase()) {
            cats.insert(code.clone());
        }
    }
    (regions, cats)
}

pub fn ground_plan(plan: Plan, question: &str) -> (Plan, Vec<String>) {
    let keyword = fallback_plan(question);
    if keyword.intent == "inspect_evidence" {
        return (keyword, vec!["Evidence id read from the question.".into()]);
    }
    let mut notes = Vec::new();
    if (plan.intent == "clarify" || plan.intent == "refuse") && keyword.intent == "opportunity_search" {
        let note = format!("Model proposed '{}' but the question names a signal: keyword plan used.", plan.intent);
        return (keyword, vec![note]);
    }
    let (regions, cats) = question_scope(question);
    if plan.intent != "opportunity_search" {
        let mut plan = plan;
        if plan.intent == "coverage" && (plan.regions != regions || plan.categories != cats) {
            notes.push("Scope grounded to the regions and categories named in the question.".into());
            plan.regions = regions;
            plan.categories = cats;
        }
        return (plan, notes);
    }
    let tools: Vec<String> = plan.detection_tools().into_iter().map(String::from).collect();
    if keyword.intent == "opportunity_search" {
        let a: BTreeSet<&String> = tools.iter().collect();
        let b: BTreeSet<&String> = keyword.tools.iter().collect();
        if a != b {
            notes.push(format!("Model chose {tools:?}; signals grounded to the question: {:?}.", keyword.tools));
        }
        let mut pr = plan.regions.clone();
        let mut pc = plan.categories.clone();
        pr.sort();
        pc.sort();
        if (pr, pc) != (keyword.regions.clone(), keyword.categories.clone()) {
            notes.push(format!(
                "Model scope regions={:?} categories={:?} grounded to the question: regions={:?} categories={:?}.",
                plan.regions, plan.categories, keyword.regions, keyword.categories
            ));
        }
        return (keyword, notes);
    }
    if tools.is_empty() || tools.len() >= 3 {
        return (keyword, vec!["Model could not tie the question to specific signals: asking for clarification.".into()]);
    }
    if plan.regions != regions || plan.categories != cats {
        notes.push("Scope grounded to the regions and categories named in the question.".into());
    }
    let mut grounded = plan;
    grounded.include_sensitivity = grounded.include_sensitivity && tools.iter().any(|t| t == "rank_blue_ocean");
    if tools.len() <= 1 {
        grounded.combine = "intersection".into();
    }
    grounded.tools = tools;
    grounded.regions = regions;
    grounded.categories = cats;
    match plan::validate(grounded) {
        Ok(p) => (p, notes),
        Err(e) => (keyword, vec![format!("Grounded plan invalid ({e:?}): keyword plan used.")]),
    }
}

pub fn make_plan(question: &str, llm: Option<&mut dyn LlmBackend>) -> PlanOutcome {
    let mut notes = Vec::new();
    let mut errors = Vec::new();
    let Some(llm) = llm else {
        notes.push("Local LLM not used for this run (Quick mode or model offline): deterministic planner used.".into());
        return PlanOutcome { plan: fallback_plan(question), source: "fallback".into(), errors, notes };
    };
    match llm_attempt(llm, &planner_user(question)) {
        Ok(Ok(p)) => {
            let (p, grounding) = ground_plan(p, question);
            notes.extend(grounding);
            return PlanOutcome { plan: p, source: "llm".into(), errors, notes };
        }
        Ok(Err(e)) => errors = e,
        Err(e) => {
            notes.push(format!("{e}; deterministic planner used."));
            return PlanOutcome { plan: fallback_plan(question), source: "fallback".into(), errors, notes };
        }
    }
    for _ in 0..config().agent.max_plan_corrections {
        match llm_attempt(llm, &planner_correction(question, &errors)) {
            Ok(Ok(p)) => {
                notes.push(format!("Corrected after validator errors: {errors:?}"));
                let (p, grounding) = ground_plan(p, question);
                notes.extend(grounding);
                return PlanOutcome { plan: p, source: "llm_corrected".into(), errors, notes };
            }
            Ok(Err(e)) => errors = e,
            Err(e) => {
                notes.push(format!("{e}"));
                break;
            }
        }
    }
    notes.push(format!("LLM plan invalid after correction: {errors:?}; deterministic planner used."));
    PlanOutcome { plan: fallback_plan(question), source: "fallback".into(), errors, notes }
}
