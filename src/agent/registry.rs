use crate::engines::{blue_ocean, coverage, emerging, seasonal, untapped};
use crate::evidence::{tool_of_code, Evidence, EvidenceRegistry, ToolResult, ToolStatus};
use crate::store::Store;
use regex::Regex;
use serde_json::json;
use std::sync::OnceLock;
use std::time::Instant;

pub const TOOL_DESCRIPTIONS: [(&str, &str); 6] = [
    ("get_coverage", "Dataset coverage, exclusions and segment eligibility"),
    ("detect_emerging", "Persistent year-on-year growth (value and invoice count)"),
    ("detect_untapped", "High external sourcing with strong demand and low local seller presence"),
    ("detect_seasonal", "Recurring month-of-year peaks validated in a holdout year"),
    ("rank_blue_ocean", "Demand and growth relative to supplier density (screening score)"),
    ("inspect_evidence", "Show one evidence object by id"),
];

pub fn evidence_id_valid(id: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^EV-[A-Z]{3}-(?:[A-Z]{2}|ALLALL)-[0-9A-F]{6}$").unwrap()).is_match(id)
}

pub fn run_tool(name: &str, store: &Store, regions: &[String], categories: &[String]) -> Option<ToolResult> {
    Some(match name {
        "get_coverage" => coverage::get_coverage(store, regions, categories),
        "detect_emerging" => emerging::detect_emerging(store, regions, categories, None),
        "detect_untapped" => untapped::detect_untapped(store, regions, categories, None),
        "detect_seasonal" => seasonal::detect_seasonal(store, regions, categories, None),
        "rank_blue_ocean" => blue_ocean::rank_blue_ocean(store, regions, categories, None),
        _ => return None,
    })
}

pub fn lookup_by_recompute(store: &Store, evidence_id: &str) -> Option<Evidence> {
    let mut parts = evidence_id.split('-');
    let (_, code, seg) = (parts.next()?, parts.next()?, parts.next()?);
    let tool = tool_of_code(code)?;
    let result = if tool == "get_coverage" {
        run_tool(tool, store, &[], &[])?
    } else {
        let mut chars = seg.chars();
        let (r, c) = (chars.next()?.to_string(), chars.next()?.to_string());
        run_tool(tool, store, &[r], &[c])?
    };
    result.by_id(evidence_id).cloned()
}

pub fn execute(
    name: &str,
    store: &Store,
    registry: &EvidenceRegistry,
    regions: &[String],
    categories: &[String],
    evidence_id: &str,
) -> ToolResult {
    if name == "inspect_evidence" {
        let t0 = Instant::now();
        let params = json!({"evidence_id": evidence_id});
        if !evidence_id_valid(evidence_id) {
            return ToolResult::error(name, "Malformed evidence id.", params);
        }
        let Some(ev) = registry.get(evidence_id).cloned().or_else(|| lookup_by_recompute(store, evidence_id)) else {
            return ToolResult::error(name, "Unknown evidence id for the active dataset and metric version.", params);
        };
        return ToolResult {
            tool: name.into(),
            status: ToolStatus::Ok,
            message: "Evidence found.".into(),
            params,
            candidates: if ev.candidate { vec![ev.evidence_id.clone()] } else { vec![] },
            evidence: vec![ev],
            latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
        };
    }
    run_tool(name, store, regions, categories)
        .unwrap_or_else(|| ToolResult::error(name, &format!("Tool '{name}' is not approved."), json!({})))
}
