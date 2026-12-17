use crate::config::config;
use crate::evidence::{scope_segments, Eligibility, Evidence, Formula, Metric, ToolResult, ToolStatus};
use crate::gates::cell_gate;
use crate::store::{seg, Store};
use serde_json::{json, Map, Value};
use std::time::Instant;

pub const TOOL: &str = "get_coverage";

pub fn get_coverage(store: &Store, regions: &[String], categories: &[String]) -> ToolResult {
    let t0 = Instant::now();
    let cfg = config();
    let w = store.windows;
    let cur = store.window_stats(w.current.0, w.current.1);
    let qa = &store.qa;
    let mut seg_status = Map::new();
    let (mut n_ok, mut n_sup, mut n_ins) = (0, 0, 0);
    for (region, category) in scope_segments(regions, categories) {
        let e = cell_gate(cur.get(&seg(&region, &category)), cfg, "current").eligibility;
        match e {
            Eligibility::Eligible => n_ok += 1,
            Eligibility::Suppressed => n_sup += 1,
            Eligibility::InsufficientEvidence => n_ins += 1,
        }
        seg_status.insert(format!("{region}{category}"), json!(e.as_str()));
    }
    let mut ev = Evidence::new(TOOL, &store.dataset_version, &cfg.metric_version, "ALL", "ALL");
    ev.windows.insert("current".into(), w.current_str());
    ev.windows.insert("reference".into(), w.reference_str());
    ev.metrics = vec![
        Metric::new("valid_coverage", "Eligible rows / total rows", Formula::Pct,
                    100.0 * qa.eligible_rows as f64 / qa.total_rows.max(1) as f64, "%")
            .frac(qa.eligible_rows as f64, qa.total_rows as f64),
        Metric::new("months", "Months covered", Formula::Identity, qa.n_months as f64, "months"),
        Metric::new("segments_eligible", "Segments eligible (current window)", Formula::Identity, n_ok as f64, "segments"),
        Metric::new("segments_suppressed", "Segments suppressed (privacy)", Formula::Identity, n_sup as f64, "segments"),
        Metric::new("segments_insufficient", "Segments with insufficient evidence", Formula::Identity, n_ins as f64,
                    "segments"),
    ];
    let excluded: Map<String, Value> = qa.excluded.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    ev.extra.insert("excluded_rows".into(), Value::Object(excluded));
    ev.extra.insert("period".into(), json!([qa.first_month, qa.last_month]));
    ev.extra.insert("segment_status".into(), Value::Object(seg_status));
    ev.caveats.push("Invoice records cover recorded transactions only; they are not a complete measure of demand.".into());
    ev.trace("window_stats", &w.current_str());
    ToolResult {
        tool: TOOL.into(),
        status: ToolStatus::Ok,
        message: format!("{} eligible rows, {} months.", qa.eligible_rows, qa.n_months),
        params: json!({"regions": regions, "categories": categories}),
        candidates: vec![],
        evidence: vec![ev],
        latency_ms: t0.elapsed().as_secs_f64() * 1000.0,
    }
}
