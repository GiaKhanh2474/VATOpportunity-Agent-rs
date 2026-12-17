pub mod blue_ocean;
pub mod coverage;
pub mod emerging;
pub mod seasonal;
pub mod untapped;

use crate::evidence::{Eligibility, Evidence, ToolResult, ToolStatus};
use serde_json::json;
use std::cmp::Ordering;
use std::time::Instant;

#[allow(clippy::too_many_arguments)]
pub(crate) fn finish(
    tool: &str,
    mut evidence: Vec<Evidence>,
    cmp: impl Fn(&Evidence, &Evidence) -> Ordering,
    regions: &[String],
    categories: &[String],
    top_k: Option<usize>,
    noun: &str,
    empty_msg: &str,
    t0: Instant,
) -> ToolResult {
    let mut cand_idx: Vec<usize> = (0..evidence.len()).filter(|&i| evidence[i].candidate).collect();
    cand_idx.sort_by(|&a, &b| cmp(&evidence[a], &evidence[b]));
    for (rank, &i) in cand_idx.iter().enumerate() {
        evidence[i].rank = Some(rank + 1);
    }
    if let Some(k) = top_k {
        cand_idx.truncate(k);
    }
    let candidates: Vec<String> = cand_idx.iter().map(|&i| evidence[i].evidence_id.clone()).collect();
    let eligible = evidence.iter().filter(|e| e.eligibility == Eligibility::Eligible).count();
    let (status, message) = if eligible > 0 {
        (
            ToolStatus::Ok,
            format!("{} {noun} among {eligible} eligible of {} segments.", candidates.len(), evidence.len()),
        )
    } else {
        (ToolStatus::InsufficientEvidence, empty_msg.to_string())
    };
    ToolResult {
        tool: tool.into(),
        status,
        message,
        params: json!({"regions": regions, "categories": categories, "top_k": top_k}),
        candidates,
        evidence,
        latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
    }
}

pub(crate) fn desc(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}
