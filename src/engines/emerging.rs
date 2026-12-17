use super::{desc, finish};
use crate::config::config;
use crate::evidence::{scope_segments, Eligibility, Evidence, Formula, Metric, ToolResult};
use crate::gates::{cell_gate, combine, median, GateResult};
use crate::months::month_str;
use crate::store::{seg, Store};
use serde_json::{json, Value};
use std::time::Instant;

pub const TOOL: &str = "detect_emerging";

pub fn detect_emerging(store: &Store, regions: &[String], categories: &[String], top_k: Option<usize>) -> ToolResult {
    let t0 = Instant::now();
    let cfg = config();
    let ec = &cfg.emerging;
    let w = store.windows;
    let cur = store.window_stats(w.current.0, w.current.1);
    let rf = store.window_stats(w.reference.0, w.reference.1);
    let monthly = store.monthly();
    let cur_months: Vec<i32> = (0..12).map(|i| w.current.0 + i).collect();
    let full = [store.qa.first_month.clone(), store.qa.last_month.clone()];
    let mut evidence = Vec::new();

    for (region, category) in scope_segments(regions, categories) {
        let key = seg(&region, &category);
        let rc = cur.get(&key);
        let rr = rf.get(&key);
        let g_cur = cell_gate(rc, cfg, "current");
        let gate = if g_cur.ok() && rr.map_or(true, |r| r.value <= 0.0 || r.invoices == 0) {
            GateResult::new(
                Eligibility::InsufficientEvidence,
                "NEWLY_OBSERVED",
                "No reference-period activity: segment is newly observed. Growth is not defined \
                 (not treated as infinite growth).",
            )
        } else {
            combine(&[g_cur, cell_gate(rr, cfg, "reference")])
        };
        let mut ev = Evidence::new(TOOL, &store.dataset_version, &cfg.metric_version, &region, &category);
        ev.windows.insert("current".into(), w.current_str());
        ev.windows.insert("reference".into(), w.reference_str());
        ev.eligibility = gate.eligibility;
        ev.quality_flags = gate.flags.clone();
        ev.reasons = gate.reasons.clone();
        ev.trace("window_stats", &w.current_str());
        ev.trace("window_stats", &w.reference_str());
        ev.trace("monthly", &full);

        if gate.ok() {
            let (rc, rr) = (rc.unwrap(), rr.unwrap());
            let series = monthly.get(&key);
            let s = |m: i32| series.and_then(|s| s.get(&m)).map_or(0.0, |a| a.value);
            let (vc, vr) = (rc.value, rr.value);
            let (nc, nr) = (rc.invoices as f64, rr.invoices as f64);
            let (qc, qr) = (rc.quantity, rr.quantity);
            let g = 100.0 * (vc / vr - 1.0);
            let h = 100.0 * (nc / nr - 1.0);
            let persistence = cur_months.iter().filter(|&&m| s(m - 12) > 0.0 && s(m) > s(m - 12)).count();
            let cur_vals: Vec<f64> = cur_months.iter().map(|&m| s(m)).collect();
            let med = median(&cur_vals);
            let max = cur_vals.iter().cloned().fold(f64::MIN, f64::max);
            let spike = med > 0.0 && max > ec.spike_ratio * med;
            let mut qg = Metric::new("quantity_growth", "Quantity growth (comparable units)", Formula::PctChange,
                                     if qr != 0.0 { 100.0 * (qc / qr - 1.0) } else { 0.0 }, "%");
            if qr > 0.0 {
                qg = qg.frac(qc, qr);
            }
            ev.metrics = vec![
                Metric::new("value_growth", "Net value growth, current vs reference 12m", Formula::PctChange, g, "%")
                    .frac(vc, vr),
                Metric::new("invoice_growth", "Distinct invoice growth", Formula::PctChange, h, "%").frac(nc, nr),
                qg,
                Metric::new("persistence", "Months with positive YoY value growth", Formula::Identity,
                            persistence as f64, "months of 12")
                    .frac(persistence as f64, 12.0),
                Metric::new("current_value", "Net value, current 12m", Formula::Identity, vc, "CNY"),
                Metric::new("current_invoices", "Distinct invoices, current 12m", Formula::Identity, nc, "invoices"),
            ];
            if spike {
                ev.quality_flags.push("ONE_MONTH_SPIKE".into());
                ev.caveats.push("A single month dominates the current window; treated as a spike, not sustained demand.".into());
            }
            if g >= ec.min_value_growth_pct && h <= ec.min_count_growth_pct {
                ev.quality_flags.push("PRICE_OR_VALUE_ONLY".into());
                ev.caveats.push("Value rose while invoice counts did not: likely price or mix change, not more transactions.".into());
            }
            ev.candidate = g >= ec.min_value_growth_pct
                && h > ec.min_count_growth_pct
                && persistence >= ec.min_persistence
                && !spike;
            if !ev.candidate && ev.reasons.is_empty() {
                ev.reasons.push(format!(
                    "Did not meet the frozen emerging-market filter (G ≥ {:.0}%, H > 0%, P ≥ {}/12, no spike).",
                    ec.min_value_growth_pct, ec.min_persistence
                ));
            }
            if let Some(series) = series {
                let months: Vec<Value> = series.keys().map(|m| json!(month_str(*m))).collect();
                let values: Vec<Value> = series.values().map(|a| json!(a.value)).collect();
                ev.series.insert("months".into(), Value::Array(months));
                ev.series.insert("values".into(), Value::Array(values));
            }
            ev.caveats.push("Observed invoice activity, not total demand; check coverage, prices and policy context before acting.".into());
        }
        evidence.push(ev);
    }

    finish(
        TOOL,
        evidence,
        |a, b| {
            desc(a.value("value_growth").unwrap(), b.value("value_growth").unwrap())
                .then(desc(a.value("persistence").unwrap(), b.value("persistence").unwrap()))
                .then(desc(a.value("current_value").unwrap(), b.value("current_value").unwrap()))
        },
        regions,
        categories,
        top_k,
        "emerging candidate(s)",
        "No segment in scope has sufficient evidence.",
        t0,
    )
}
