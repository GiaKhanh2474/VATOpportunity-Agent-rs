mod common;

use common::{approx, make_store, monthly_rows, months, one, rows, Spec};
use vatopp::engines::blue_ocean::rank_blue_ocean;
use vatopp::engines::emerging::detect_emerging;
use vatopp::engines::seasonal::detect_seasonal;
use vatopp::engines::untapped::detect_untapped;
use vatopp::evidence::{Eligibility, ToolStatus};

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn d() -> Spec {
    Spec::default()
}

#[test]
fn emerging_exact_metrics() {
    let mut recs = monthly_rows("A", "H", &months(2024), 3, 100.0, &d());
    recs.extend(monthly_rows("A", "H", &months(2025), 4, 150.0, &d()));
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert_eq!(ev.eligibility, Eligibility::Eligible);
    assert!(approx(ev.value("value_growth").unwrap(), 100.0));
    assert!(approx(ev.value("invoice_growth").unwrap(), 100.0 * (48.0 / 36.0 - 1.0)));
    assert_eq!(ev.value("persistence"), Some(12.0));
    assert!(ev.candidate && ev.rank == Some(1));
}

#[test]
fn emerging_spike_is_flagged_not_candidate() {
    let m25 = months(2025);
    let mut recs = monthly_rows("A", "H", &months(2024), 3, 100.0, &d());
    recs.extend(monthly_rows("A", "H", &m25[..11], 3, 100.0, &d()));
    recs.extend(rows("A", "H", "2025-12", 30, 100.0, &Spec { start: 500, ..d() }));
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert!(approx(ev.value("value_growth").unwrap(), 75.0));
    assert!(ev.quality_flags.contains(&"ONE_MONTH_SPIKE".to_string()) && !ev.candidate);
}

#[test]
fn emerging_price_only_is_flagged() {
    let mut recs = monthly_rows("A", "H", &months(2024), 3, 100.0, &d());
    recs.extend(monthly_rows("A", "H", &months(2025), 3, 160.0, &d()));
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert!(approx(ev.value("value_growth").unwrap(), 60.0));
    assert!(ev.quality_flags.contains(&"PRICE_OR_VALUE_ONLY".to_string()) && !ev.candidate);
}

#[test]
fn emerging_newly_observed_is_not_infinite_growth() {
    let recs = monthly_rows("A", "H", &months(2025), 4, 100.0, &d());
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert_eq!(ev.eligibility, Eligibility::InsufficientEvidence);
    assert!(ev.quality_flags.contains(&"NEWLY_OBSERVED".to_string()));
    assert!(ev.metrics.is_empty() && res.status == ToolStatus::InsufficientEvidence);
}

#[test]
fn small_cell_suppressed_and_no_metrics_disclosed() {
    let few = Spec { n_buyers: 5, ..d() };
    let mut recs = monthly_rows("A", "H", &months(2024), 3, 100.0, &few);
    recs.extend(monthly_rows("A", "H", &months(2025), 4, 100.0, &few));
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert_eq!(ev.eligibility, Eligibility::Suppressed);
    assert!(ev.metrics.is_empty() && ev.series.is_empty());
}

#[test]
fn dominance_rule_suppresses() {
    let mut recs = Vec::new();
    for m in months(2024).iter().chain(months(2025).iter()) {
        let mm: usize = m[5..].parse().unwrap();
        let start = mm * 3 + if m.as_str() < "2025" { 0 } else { 100 };
        recs.extend(rows(
            "A",
            "H",
            m,
            3,
            100.0,
            &Spec { start, n_sellers: 11, seller_prefix: Some("S-A-H1".into()), tag: "x".into(), ..d() },
        ));
        recs.extend(rows(
            "A",
            "H",
            m,
            1,
            5000.0,
            &Spec { seller_prefix: Some("S-A-DOM".into()), n_sellers: 1, tag: "d".into(), ..d() },
        ));
    }
    let res = detect_emerging(&make_store(recs), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert_eq!(ev.eligibility, Eligibility::Suppressed);
    assert!(ev.quality_flags.contains(&"DOMINANCE".to_string()));
}

fn untapped_fixture(a_local_sellers: usize) -> vatopp::store::Store {
    let mut recs = Vec::new();
    for (region, n_loc, n_ext) in [("A", 1, 4), ("B", 3, 2), ("C", 2, 2), ("D", 3, 3)] {
        let n_loc_sellers = if region == "A" { a_local_sellers } else { 6 };
        for (idx, m) in months(2025).iter().enumerate() {
            recs.extend(rows(
                region,
                "H",
                m,
                n_loc,
                100.0,
                &Spec { start: idx * n_loc, n_sellers: n_loc_sellers, tag: "L".into(), ..d() },
            ));
            recs.extend(rows(
                region,
                "H",
                m,
                n_ext,
                100.0,
                &Spec { start: idx * n_ext, seller_region: Some("E".into()), tag: "X".into(), ..d() },
            ));
        }
    }
    make_store(recs)
}

#[test]
fn untapped_exact_metrics_and_peer_filter() {
    let res = detect_untapped(&untapped_fixture(3), &[], &s(&["H"]), None);
    let a = one(&res, "A", "H");
    assert!(approx(a.value("external_share").unwrap(), 80.0));
    assert!(approx(a.value("local_seller_density").unwrap(), 25.0));
    assert!(approx(a.value("peer_median_value").unwrap(), 6000.0));
    assert!(approx(a.value("peer_median_density").unwrap(), 50.0));
    assert!(a.candidate && res.candidates == vec![a.evidence_id.clone()]);
    assert!(!one(&res, "B", "H").candidate);
    assert_ne!(one(&res, "E", "H").eligibility, Eligibility::Eligible);
}

#[test]
fn untapped_component_suppression() {
    let res = detect_untapped(&untapped_fixture(2), &[], &s(&["H"]), None);
    let a = one(&res, "A", "H");
    assert_eq!(a.eligibility, Eligibility::Suppressed);
    assert!(a.quality_flags.contains(&"COMPONENT_SUPPRESSED".to_string()));
    assert!(one(&res, "B", "H").quality_flags.contains(&"TOO_FEW_PEERS".to_string()));
}

fn seasonal_fixture(holdout_peak: bool) -> vatopp::store::Store {
    let mut recs = Vec::new();
    for year in [2023, 2024, 2025] {
        for (idx, m) in months(year).iter().enumerate() {
            let peak = m.ends_with("-06") && (holdout_peak || !m.starts_with("2025"));
            recs.extend(rows("A", "H", m, if peak { 24 } else { 12 }, 100.0, &Spec { start: idx * 24, ..d() }));
        }
    }
    make_store(recs)
}

#[test]
fn seasonal_index_and_holdout_recurrence() {
    let res = detect_seasonal(&seasonal_fixture(true), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert!(approx(ev.value("seasonal_index_Jun").unwrap(), 2400.0 / 1300.0));
    assert_eq!(ev.extra["peak_months"], serde_json::json!(["Jun"]));
    assert!(ev.candidate);
    assert!(ev.value("holdout_mae_seasonal").unwrap() < ev.value("holdout_mae_flat").unwrap());
}

#[test]
fn seasonal_not_recurred_is_not_candidate() {
    let res = detect_seasonal(&seasonal_fixture(false), &s(&["A"]), &s(&["H"]), None);
    let ev = one(&res, "A", "H");
    assert!(ev.quality_flags.contains(&"NOT_RECURRED_IN_HOLDOUT".to_string()) && !ev.candidate);
}

#[test]
fn blue_ocean_score_and_ranking() {
    let wide = Spec { n_buyers: 24, n_sellers: 10, ..d() };
    let mut recs = monthly_rows("A", "H", &months(2024), 3, 100.0, &wide);
    recs.extend(monthly_rows("A", "H", &months(2025), 6, 100.0, &wide));
    for (region, n_ref, n_cur) in [("B", 4, 4), ("C", 3, 4), ("D", 3, 3)] {
        recs.extend(monthly_rows(region, "H", &months(2024), n_ref, 100.0, &d()));
        recs.extend(monthly_rows(region, "H", &months(2025), n_cur, 100.0, &d()));
    }
    let res = rank_blue_ocean(&make_store(recs), &[], &s(&["H"]), None);
    let a = one(&res, "A", "H");
    let c = one(&res, "C", "H");
    assert!(approx(a.value("supplier_density").unwrap(), 100.0 * 10.0 / 24.0));
    assert_eq!((a.value("pV"), a.value("pG"), a.value("pD")), (Some(1.0), Some(1.0), Some(0.0)));
    assert!(approx(a.value("score").unwrap(), 100.0) && a.candidate);
    assert_eq!(a.extra["rank_stable"], serde_json::json!(true));
    let expected = 100.0 * (0.35 * 0.5 + 0.40 * 2.0 / 3.0 + 0.25 * (1.0 - 2.0 / 3.0));
    assert!(approx(c.value("score").unwrap(), expected));
    assert!(!c.candidate);
}
