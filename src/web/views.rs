use super::state::{Screening, SIGNALS};
use crate::agent::narrator::thousands;
use crate::config::{category_label, region_label, taxonomy};
use crate::evidence::{Eligibility, Evidence, Formula};
use crate::months::{month_str, parse_month};
use crate::store::{seg, Store};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub fn status_of(ev: &Evidence) -> &'static str {
    match ev.eligibility {
        Eligibility::Suppressed => "suppressed",
        Eligibility::InsufficientEvidence => "insufficient",
        Eligibility::Eligible if ev.candidate => "candidate",
        Eligibility::Eligible => "screened",
    }
}

pub fn status_label(status: &str) -> &'static str {
    match status {
        "candidate" => "Candidate",
        "screened" => "Screened out",
        "insufficient" => "Insufficient evidence",
        _ => "Suppressed",
    }
}

fn na() -> Value {
    json!({"text": "—", "sort": null, "cls": "na"})
}

pub fn cell(ev: &Evidence, name: &str) -> Value {
    let Some(m) = ev.metric(name).filter(|_| ev.eligibility != Eligibility::Suppressed) else { return na() };
    let v = m.value;
    let (text, cls) = if m.formula == Formula::PctChange {
        let (arrow, cls) = if v > 0.0 { ("▲", "up") } else if v < 0.0 { ("▼", "down") } else { ("", "") };
        (format!("{arrow} {v:+.1}%"), cls)
    } else {
        let t = match m.unit.as_str() {
            "%" => format!("{v:.1}%"),
            "CNY" => thousands(v),
            "months of 12" => format!("{v:.0}/12"),
            "0–100" => format!("{v:.1}"),
            "segments" | "months" | "regions" | "peers" | "invoices" => thousands(v),
            _ => format!("{v:.2}"),
        };
        (t, "")
    };
    json!({"text": text, "sort": v, "cls": cls})
}

fn seasonal_cells(ev: &Evidence) -> Vec<Value> {
    if ev.eligibility == Eligibility::Suppressed {
        return vec![na(), na(), na()];
    }
    let peaks: Vec<String> = ev
        .extra
        .get("peak_months")
        .and_then(|p| p.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if peaks.is_empty() {
        return vec![json!({"text": "none", "sort": 0, "cls": "na"}), na(), na()];
    }
    let idx = |p: &String| ev.value(&format!("seasonal_index_{p}")).unwrap_or(0.0);
    let top = peaks.iter().max_by(|a, b| idx(a).partial_cmp(&idx(b)).unwrap()).unwrap();
    vec![
        json!({"text": peaks.join(", "), "sort": peaks.len(), "cls": ""}),
        cell(ev, &format!("seasonal_index_{top}")),
        cell(ev, &format!("holdout_index_{top}")),
    ]
}

pub fn columns(signal: &str) -> Vec<(&'static str, Option<&'static str>)> {
    match signal {
        "untapped" => vec![
            ("External share", Some("external_share")),
            ("Local sellers /100 buyers", Some("local_seller_density")),
            ("Demand (CNY)", Some("demand_value")),
            ("Peer median demand", Some("peer_median_value")),
        ],
        "seasonal" => vec![("Peak months", None), ("Seasonal index", None), ("Holdout index", None)],
        "blue_ocean" => vec![
            ("Score", Some("score")),
            ("Value growth", Some("value_growth")),
            ("Sellers /100 buyers", Some("supplier_density")),
            ("Demand (CNY)", Some("demand_value")),
        ],
        _ => vec![
            ("Value growth", Some("value_growth")),
            ("Invoice growth", Some("invoice_growth")),
            ("Persistence", Some("persistence")),
            ("Current value (CNY)", Some("current_value")),
        ],
    }
}

pub fn column_help() -> Value {
    json!({
        "Value growth": "Net invoice value in the latest 12 complete months compared with the previous 12 (%).",
        "Invoice growth": "Change in the number of invoices between the two windows (%).",
        "Persistence": "Months of the latest 12 whose value exceeded the same month a year earlier.",
        "Current value (CNY)": "Net invoice value bought by the segment in the latest 12 months.",
        "External share": "Share of purchase value bought from sellers registered in other regions.",
        "Local sellers /100 buyers": "Distinct local sellers per 100 distinct buyers in the segment.",
        "Demand (CNY)": "Net purchase value of the segment in the latest 12 months.",
        "Peer median demand": "Median demand for the same category across the other regions.",
        "Peak months": "Months whose seasonal index is at least 1.25 in both training years.",
        "Seasonal index": "Mean of the two training years' monthly index for the strongest peak (1 = average month).",
        "Holdout index": "The same month's index in the held-out third year.",
        "Score": "Blue-ocean screening score from 0 to 100: percentile of volume, growth and inverse seller density.",
        "Sellers /100 buyers": "Distinct sellers serving the segment per 100 distinct buyers."
    })
}

pub fn explorer_rows(scr: &Screening, signal: &str, region: &str, category: &str) -> Vec<Value> {
    let cols = columns(signal);
    let mut rows: Vec<(usize, usize, String, Value)> = Vec::new();
    for ev in &scr.get(signal).evidence {
        if (!region.is_empty() && ev.region != region) || (!category.is_empty() && ev.category != category) {
            continue;
        }
        let st = status_of(ev);
        let cells: Vec<Value> = if signal == "seasonal" {
            seasonal_cells(ev)
        } else {
            cols.iter().map(|(_, n)| n.map(|n| cell(ev, n)).unwrap_or_else(na)).collect()
        };
        let note = if signal == "blue_ocean" && st == "candidate" {
            if ev.extra.get("rank_stable").and_then(|v| v.as_bool()).unwrap_or(false) { "stable" } else { "weight-sensitive" }
        } else {
            ""
        };
        let order = ["candidate", "screened", "insufficient", "suppressed"].iter().position(|s| *s == st).unwrap();
        rows.push((
            order,
            ev.rank.unwrap_or(999),
            ev.evidence_id.clone(),
            json!({"id": ev.evidence_id, "region": ev.region, "category": ev.category,
                   "segment": format!("{} · {}", region_label(&ev.region), category_label(&ev.category)),
                   "status": st, "status_label": status_label(st), "rank": ev.rank, "cells": cells,
                   "flags": ev.quality_flags, "note": note}),
        ));
    }
    rows.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    rows.into_iter().map(|r| r.3).collect()
}

fn hits(scr: &Screening) -> BTreeMap<String, Vec<String>> {
    let mut hits: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, _, label) in SIGNALS {
        for ev in scr.get(key).candidate_evidence() {
            hits.entry(format!("{}{}", ev.region, ev.category)).or_default().push(label.to_string());
        }
    }
    hits
}

pub fn hot_list(scr: &Screening, n: usize) -> Value {
    let mut segs: BTreeMap<String, (String, String, Vec<String>, Vec<String>, f64)> = BTreeMap::new();
    for (key, _, label) in SIGNALS {
        for ev in scr.get(key).candidate_evidence() {
            let seg = segs
                .entry(format!("{}{}", ev.region, ev.category))
                .or_insert_with(|| (ev.region.clone(), ev.category.clone(), vec![], vec![], 0.0));
            seg.2.push(label.to_string());
            seg.3.push(ev.evidence_id.clone());
            if key == "blue_ocean" {
                seg.4 = ev.value("score").unwrap_or(0.0);
            }
        }
    }
    let mut ranked: Vec<_> = segs.into_values().collect();
    ranked.sort_by(|a, b| {
        b.2.len()
            .cmp(&a.2.len())
            .then(b.4.partial_cmp(&a.4).unwrap_or(std::cmp::Ordering::Equal))
            .then(a.0.cmp(&b.0))
            .then(a.1.cmp(&b.1))
    });
    Value::Array(
        ranked
            .into_iter()
            .take(n)
            .map(|(region, category, signals, evidence, score)| {
                json!({"region": region, "category": category, "signals": signals, "evidence": evidence,
                       "score": score, "label": format!("{} · {}", region_label(&region), category_label(&category))})
            })
            .collect(),
    )
}

pub fn matrix(scr: &Screening) -> Value {
    let tax = taxonomy();
    let seg_status = scr.coverage().extra.get("segment_status").cloned().unwrap_or(json!({}));
    let hits = hits(scr);
    let regions = tax.region_codes();
    let cats = tax.category_codes();
    let mut cells = Vec::new();
    for (yi, r) in regions.iter().enumerate() {
        for (xi, c) in cats.iter().enumerate() {
            let key = format!("{r}{c}");
            let st = seg_status.get(&key).and_then(|s| s.as_str()).unwrap_or("ELIGIBLE").to_string();
            let sig = hits.get(&key).cloned().unwrap_or_default();
            let value = if st == "SUPPRESSED" {
                json!(-1)
            } else if st == "INSUFFICIENT_EVIDENCE" && sig.is_empty() {
                json!(-0.5)
            } else {
                json!(sig.len())
            };
            cells.push(json!({"x": xi, "y": yi, "value": value, "signals": sig, "status": st,
                              "label": format!("{} · {}", region_label(r), category_label(c)),
                              "region": r, "category": c}));
        }
    }
    json!({
        "regions": regions.iter().map(|r| region_label(r)).collect::<Vec<_>>(),
        "region_codes": regions,
        "categories": cats.iter().map(|c| format!("{c} {}", tax.categories[c].name)).collect::<Vec<_>>(),
        "category_codes": cats,
        "cells": cells,
    })
}

pub fn overview(store: &Store, scr: &Screening) -> Value {
    let cov = scr.coverage();
    let m = matrix(scr);
    let counts: Map<String, Value> =
        SIGNALS.iter().map(|(k, _, _)| (k.to_string(), json!(scr.get(k).candidates.len()))).collect();
    let mut multi: Vec<(String, Vec<String>)> = hits(scr).into_iter().filter(|(_, v)| v.len() >= 2).collect();
    multi.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
    let n_seg = m["cells"].as_array().map(|a| a.len()).unwrap_or(0);
    let count = |n: &str| cov.value(n).unwrap_or(0.0) as i64;
    let (suppressed, insufficient) = (count("segments_suppressed"), count("segments_insufficient"));
    let cur = store.windows.current_str();
    let label_of = |k: &str| {
        let (r, c) = k.split_at(1);
        format!("{} · {}", region_label(r), category_label(c))
    };
    let lead = multi
        .first()
        .map(|(k, sig)| format!(" The strongest overlap is {} ({}).", label_of(k), sig.join(" + ")))
        .unwrap_or_default();
    let c = |k: &str| counts[k].as_u64().unwrap_or(0);
    let conclusion = format!(
        "In the latest 12 complete months ({} to {}) compared with the previous 12, {} segments show persistent \
         growth, {} rely mainly on sellers from other regions, {} have a recurring seasonal peak and {} rank as \
         blue-ocean candidates. {} segments meet two or more signals.{lead} {suppressed} of {n_seg} segments are \
         suppressed for privacy and {insufficient} lack enough evidence; they are shown as unavailable, not as zero.",
        cur[0],
        cur[1],
        c("emerging"),
        c("untapped"),
        c("seasonal"),
        c("blue_ocean"),
        multi.len()
    );
    let multi_items: Vec<Value> = multi
        .iter()
        .map(|(k, v)| {
            let (r, c) = k.split_at(1);
            json!({"key": [r, c], "label": label_of(k), "signals": v})
        })
        .collect();
    json!({
        "conclusion": conclusion, "counts": counts, "multi": multi_items, "matrix": m, "coverage": cov,
        "n_segments": n_seg, "suppressed": suppressed, "insufficient": insufficient,
        "eligible": count("segments_eligible"),
    })
}

fn months_between(a: &str, b: &str) -> Vec<String> {
    match (parse_month(a), parse_month(b)) {
        (Some(x), Some(y)) => (x..=y).map(month_str).collect(),
        _ => vec![],
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

pub fn segment_series(store: &Store, ev: &Evidence) -> Value {
    if ev.eligibility == Eligibility::Suppressed || ev.region == "ALL" {
        return Value::Null;
    }
    if ev.tool == "detect_seasonal" && !ev.series.is_empty() {
        let mut out = Map::new();
        out.insert("kind".into(), json!("seasonal"));
        out.extend(ev.series.clone());
        return Value::Object(out);
    }
    let w = store.windows;
    let (cur, refw) = (w.current_str(), w.reference_str());
    let monthly = store.monthly();
    let series = monthly.get(&seg(&ev.region, &ev.category));
    let value_at = |m: &str| -> f64 {
        let Some(s) = series else { return 0.0 };
        parse_month(m).and_then(|k| s.get(&k)).map(|a| round2(a.value)).unwrap_or(0.0)
    };
    let cur_months = months_between(&cur[0], &cur[1]);
    let ref_months = months_between(&refw[0], &refw[1]);
    json!({
        "kind": "trend",
        "labels": cur_months.iter().map(|m| m[5..].to_string()).collect::<Vec<_>>(),
        "reference": ref_months.iter().map(|m| value_at(m)).collect::<Vec<_>>(),
        "current": cur_months.iter().map(|m| value_at(m)).collect::<Vec<_>>(),
        "reference_label": format!("{} to {}", refw[0], refw[1]),
        "current_label": format!("{} to {}", cur[0], cur[1]),
    })
}

pub fn peer_benchmark(scr: &Screening, ev: &Evidence) -> Vec<Value> {
    let Some((key, _, _)) = SIGNALS.iter().find(|(_, tool, _)| *tool == ev.tool) else { return vec![] };
    let metric = match *key {
        "untapped" => "external_share",
        "blue_ocean" => "score",
        "emerging" => "value_growth",
        _ => return vec![],
    };
    scr.get(key)
        .evidence
        .iter()
        .filter(|p| p.category == ev.category)
        .map(|p| {
            let val = if p.eligibility == Eligibility::Suppressed { None } else { p.value(metric).map(round2) };
            json!({"region": region_label(&p.region), "value": val, "self": p.region == ev.region,
                   "status": status_of(p)})
        })
        .collect()
}
