use super::{desc, finish};
use crate::config::{config, taxonomy, BlueWeights};
use crate::evidence::{scope_segments, Eligibility, Evidence, Formula, Metric, ToolResult};
use crate::gates::{cell_gate, combine, median, percentile_ranks, rank_desc_min, GateResult};
use crate::store::{seg, Store};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub const TOOL: &str = "rank_blue_ocean";

pub fn weight_sets(base: &BlueWeights, delta: f64) -> Vec<(String, [f64; 3])> {
    let keys = ["volume", "growth", "inverse_density"];
    let b = [base.volume, base.growth, base.inverse_density];
    let mut sets = vec![("base".to_string(), b), ("equal".to_string(), [1.0 / 3.0; 3])];
    for (i, k) in keys.iter().enumerate() {
        for (sign, tag) in [(1.0, "+"), (-1.0, "-")] {
            let mut w = b;
            w[i] = (w[i] + sign * delta).max(0.0);
            let tot: f64 = w.iter().sum();
            sets.push((format!("{k}{tag}{delta:.2}"), [w[0] / tot, w[1] / tot, w[2] / tot]));
        }
    }
    sets
}

pub fn hhi_band(hhi: f64) -> &'static str {
    if hhi < 1000.0 {
        "unconcentrated (HHI < 1,000)"
    } else if hhi <= 1800.0 {
        "moderately concentrated (HHI 1,000–1,800)"
    } else {
        "highly concentrated (HHI > 1,800)"
    }
}

struct PeerRow {
    v: f64,
    g: f64,
    d: f64,
    pv: f64,
    pg: f64,
    pd: f64,
    scores: Vec<f64>,
    ranks: Vec<usize>,
}

pub fn rank_blue_ocean(store: &Store, regions: &[String], categories: &[String], top_k: Option<usize>) -> ToolResult {
    let t0 = Instant::now();
    let cfg = config();
    let bc = &cfg.blue_ocean;
    let w = store.windows;
    let cur = store.window_stats(w.current.0, w.current.1);
    let rf = store.window_stats(w.reference.0, w.reference.1);
    let all_regions = taxonomy().region_codes();
    let wanted: BTreeSet<(String, String)> = scope_segments(regions, categories).into_iter().collect();
    let cats: BTreeSet<String> = wanted.iter().map(|(_, c)| c.clone()).collect();
    let wsets = weight_sets(&bc.weights, bc.sensitivity_delta);
    let mut evidence = Vec::new();

    for category in &cats {
        let mut gates: BTreeMap<String, GateResult> = BTreeMap::new();
        for region in &all_regions {
            let key = seg(region, category);
            let (rc, rr) = (cur.get(&key), rf.get(&key));
            let mut gate = combine(&[cell_gate(rc, cfg, "current"), cell_gate(rr, cfg, "reference")]);
            if gate.ok() && rr.unwrap().value <= 0.0 {
                gate = GateResult::new(Eligibility::InsufficientEvidence, "NO_BASELINE", "No reference baseline.");
            }
            gates.insert(region.clone(), gate);
        }
        let peers: Vec<String> = all_regions.iter().filter(|r| gates[*r].ok()).cloned().collect();
        let mut table: BTreeMap<String, PeerRow> = BTreeMap::new();
        let (mut med_v, mut med_d) = (f64::NAN, f64::NAN);
        let enough = peers.len() >= bc.min_peers;
        if enough {
            let v: Vec<f64> = peers.iter().map(|r| cur[&seg(r, category)].value).collect();
            let g: Vec<f64> =
                peers.iter().map(|r| 100.0 * (cur[&seg(r, category)].value / rf[&seg(r, category)].value - 1.0)).collect();
            let d: Vec<f64> = peers
                .iter()
                .map(|r| {
                    let s = &cur[&seg(r, category)];
                    100.0 * s.sellers as f64 / s.buyers as f64
                })
                .collect();
            let (pv, pg, pd) = (percentile_ranks(&v), percentile_ranks(&g), percentile_ranks(&d));
            let scores: Vec<Vec<f64>> = wsets
                .iter()
                .map(|(_, [wv, wg, wd])| {
                    (0..peers.len()).map(|i| 100.0 * (wv * pv[i] + wg * pg[i] + wd * (1.0 - pd[i]))).collect()
                })
                .collect();
            let ranks: Vec<Vec<usize>> = scores.iter().map(|s| rank_desc_min(s)).collect();
            med_v = median(&v);
            med_d = median(&d);
            for (i, r) in peers.iter().enumerate() {
                table.insert(
                    r.clone(),
                    PeerRow {
                        v: v[i],
                        g: g[i],
                        d: d[i],
                        pv: pv[i],
                        pg: pg[i],
                        pd: pd[i],
                        scores: scores.iter().map(|s| s[i]).collect(),
                        ranks: ranks.iter().map(|r| r[i]).collect(),
                    },
                );
            }
        }

        for region in &all_regions {
            if !wanted.contains(&(region.clone(), category.clone())) {
                continue;
            }
            let gate = &gates[region];
            let mut ev = Evidence::new(TOOL, &store.dataset_version, &cfg.metric_version, region, category);
            ev.windows.insert("current".into(), w.current_str());
            ev.windows.insert("reference".into(), w.reference_str());
            ev.eligibility = gate.eligibility;
            ev.quality_flags = gate.flags.clone();
            ev.reasons = gate.reasons.clone();
            ev.trace("window_stats", &w.current_str());
            ev.trace("window_stats", &w.reference_str());
            if gate.ok() && !enough {
                ev.eligibility = Eligibility::InsufficientEvidence;
                ev.quality_flags.push("TOO_FEW_PEERS".into());
                ev.reasons.push(format!("Fewer than {} eligible regions in this category.", bc.min_peers));
            }
            if ev.eligibility == Eligibility::Eligible {
                let t = &table[region];
                let key = seg(region, category);
                let (rc, rr) = (&cur[&key], &rf[&key]);
                let base = wsets[0].1;
                ev.metrics = vec![
                    Metric::new("demand_value", "Net value, current 12m", Formula::Identity, t.v, "CNY"),
                    Metric::new("value_growth", "Net value growth vs reference 12m", Formula::PctChange, t.g, "%")
                        .frac(rc.value, rr.value),
                    Metric::new("supplier_density", "Distinct sellers per 100 distinct buyers", Formula::Per100, t.d,
                                "per 100 buyers")
                        .frac(rc.sellers as f64, rc.buyers as f64),
                    Metric::new("pV", "Percentile rank of demand (within category)", Formula::Identity, t.pv, "0–1"),
                    Metric::new("pG", "Percentile rank of growth", Formula::Identity, t.pg, "0–1"),
                    Metric::new("pD", "Percentile rank of supplier density", Formula::Identity, t.pd, "0–1"),
                    Metric::new("score", "Blue-ocean screening score", Formula::WeightedScore, t.scores[0], "0–100")
                        .comps(vec![t.pv, t.pg, 1.0 - t.pd])
                        .weighted(base.to_vec()),
                    Metric::new("peer_count", "Eligible peer regions", Formula::Identity, table.len() as f64, "regions"),
                ];
                let mut ranks = Map::new();
                for (k, (name, _)) in wsets.iter().enumerate() {
                    ranks.insert(name.clone(), json!(t.ranks[k]));
                }
                let stable = t.ranks.iter().min() == t.ranks.iter().max();
                ev.extra.insert("rank_in_category".into(), json!(t.ranks[0]));
                ev.extra.insert("sensitivity_ranks".into(), Value::Object(ranks));
                ev.extra.insert("rank_stable".into(), json!(stable));
                ev.extra.insert(
                    "concentration".into(),
                    json!(rc.hhi.map(hhi_band).unwrap_or("unavailable")),
                );
                ev.extra.insert("peer_median_value".into(), json!(med_v));
                ev.extra.insert("peer_median_density".into(), json!(med_d));
                let passes = t.g > 0.0 && t.v >= med_v && t.d <= med_d;
                ev.candidate = passes && t.scores[0] >= bc.min_score;
                if !ev.candidate {
                    ev.reasons.push(format!(
                        "Did not meet the screening filter (growth > 0, demand ≥ peer median, supplier density ≤ \
                         peer median, score ≥ {:.0}).",
                        bc.min_score
                    ));
                }
                ev.caveats.push("Screening heuristic only. Low supplier density can reflect barriers, concentration \
                                 or missing coverage; validate substitution, capacity, willingness to pay and \
                                 feasibility before recommending entry.".into());
            }
            evidence.push(ev);
        }
    }

    finish(
        TOOL,
        evidence,
        |a, b| desc(a.value("score").unwrap(), b.value("score").unwrap()),
        regions,
        categories,
        top_k,
        "blue-ocean screening candidate(s)",
        "No segment in scope has sufficient evidence for peer ranking.",
        t0,
    )
}
