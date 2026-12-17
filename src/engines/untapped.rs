use super::{desc, finish};
use crate::config::{config, taxonomy};
use crate::evidence::{scope_segments, Eligibility, Evidence, Formula, Metric, ToolResult};
use crate::gates::{cell_gate, median, GateResult};
use crate::store::seg;
use crate::store::Store;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub const TOOL: &str = "detect_untapped";
pub const INTERPRETATION: &str = "High external sourcing may reflect specialisation, scale economies, logistics or \
headquarters registration rather than unmet demand. Do not infer import substitution; request capacity, \
transport-cost and customer evidence first.";

pub fn detect_untapped(store: &Store, regions: &[String], categories: &[String], top_k: Option<usize>) -> ToolResult {
    let t0 = Instant::now();
    let cfg = config();
    let (uc, priv_) = (&cfg.untapped, &cfg.privacy);
    let w = store.windows;
    let cur = store.window_stats(w.current.0, w.current.1);
    let all_regions = taxonomy().region_codes();
    let wanted: BTreeSet<(String, String)> = scope_segments(regions, categories).into_iter().collect();
    let cats: BTreeSet<String> = wanted.iter().map(|(_, c)| c.clone()).collect();
    let mut evidence = Vec::new();

    for category in &cats {
        let mut gates: BTreeMap<String, GateResult> = BTreeMap::new();
        for region in &all_regions {
            let row = cur.get(&seg(region, category));
            let mut gate = cell_gate(row, cfg, "current");
            if gate.ok() {
                let row = row.unwrap();
                if row.local_sellers > 0 && row.local_sellers < priv_.min_component_units {
                    gate = GateResult::new(
                        Eligibility::Suppressed,
                        "COMPONENT_SUPPRESSED",
                        "Local/external split suppressed: local supplier component below minimum support.",
                    );
                } else if row.gross_valid_value > 0.0
                    && 100.0 * row.credit_value / row.gross_valid_value > cfg.volume.max_credit_share_pct
                {
                    gate = GateResult::new(
                        Eligibility::InsufficientEvidence,
                        "CREDIT_DISTORTION",
                        "Credit notes distort the sourcing ratio; abstaining.",
                    );
                }
            }
            gates.insert(region.clone(), gate);
        }
        let peers: Vec<&String> = all_regions.iter().filter(|r| gates[*r].ok()).collect();
        let enough = peers.len() >= uc.min_peers;
        let peer_rows: Vec<_> = peers.iter().map(|r| &cur[&seg(r, category)]).collect();
        let med_v = median(&peer_rows.iter().map(|s| s.value).collect::<Vec<_>>());
        let med_dl = median(&peer_rows.iter().map(|s| 100.0 * s.local_sellers as f64 / s.buyers as f64).collect::<Vec<_>>());

        for region in &all_regions {
            if !wanted.contains(&(region.clone(), category.clone())) {
                continue;
            }
            let gate = &gates[region];
            let mut ev = Evidence::new(TOOL, &store.dataset_version, &cfg.metric_version, region, category);
            ev.windows.insert("current".into(), w.current_str());
            ev.eligibility = gate.eligibility;
            ev.quality_flags = gate.flags.clone();
            ev.reasons = gate.reasons.clone();
            ev.trace("window_stats", &w.current_str());
            if gate.ok() && !enough {
                ev.eligibility = Eligibility::InsufficientEvidence;
                ev.quality_flags.push("TOO_FEW_PEERS".into());
                ev.reasons.push(format!(
                    "Fewer than {} eligible regions in this category for a peer comparison.",
                    uc.min_peers
                ));
            }
            if ev.eligibility == Eligibility::Eligible {
                let row = &cur[&seg(region, category)];
                let (v, ext, b) = (row.value, row.external_value, row.buyers as f64);
                let (local, sellers) = (row.local_sellers as f64, row.sellers as f64);
                let e_share = 100.0 * ext / v;
                let d_l = 100.0 * local / b;
                ev.metrics = vec![
                    Metric::new("external_share", "Share of net purchases from sellers outside the region",
                                Formula::Pct, e_share, "%").frac(ext, v),
                    Metric::new("local_seller_density", "Local sellers per 100 buyers", Formula::Per100, d_l,
                                "per 100 buyers").frac(local, b),
                    Metric::new("local_supplier_share", "Local share of distinct sellers", Formula::Pct,
                                100.0 * local / sellers, "%").frac(local, sellers),
                    Metric::new("demand_value", "Net purchases, current 12m", Formula::Identity, v, "CNY"),
                    Metric::new("peer_median_value", "Peer median net purchases (same category)", Formula::Identity,
                                med_v, "CNY"),
                    Metric::new("peer_median_density", "Peer median local sellers per 100 buyers", Formula::Identity,
                                med_dl, "per 100 buyers"),
                    Metric::new("peer_count", "Eligible peer regions", Formula::Identity, peers.len() as f64, "regions"),
                ];
                ev.candidate = e_share >= uc.min_external_share_pct && v >= med_v && d_l <= med_dl;
                if !ev.candidate {
                    ev.reasons.push(format!(
                        "Did not meet the frozen untapped filter (E ≥ {:.0}%, demand ≥ peer median, local density ≤ peer median).",
                        uc.min_external_share_pct
                    ));
                }
                ev.caveats.push(INTERPRETATION.into());
            }
            evidence.push(ev);
        }
    }

    finish(
        TOOL,
        evidence,
        |a, b| {
            desc(a.value("external_share").unwrap(), b.value("external_share").unwrap())
                .then(desc(a.value("demand_value").unwrap(), b.value("demand_value").unwrap()))
        },
        regions,
        categories,
        top_k,
        "untapped candidate(s)",
        "No segment in scope has sufficient evidence for a sourcing comparison.",
        t0,
    )
}
