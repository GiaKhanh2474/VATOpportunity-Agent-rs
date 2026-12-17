use super::narrator::Narrative;
use crate::config::config;
use crate::data_io::Row;
use crate::evidence::{Eligibility, Evidence, Formula, Metric};
use crate::months::parse_month;
use crate::store::Store;
use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::OnceLock;

const TOL: f64 = 1e-6;
const BOUNDED_PCT: [&str; 3] = ["external_share", "local_supplier_share", "valid_coverage"];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerificationReport {
    pub checked_metrics: usize,
    pub independent_checks: usize,
    pub narrative_checks: usize,
    pub issues: Vec<String>,
    #[serde(default)]
    pub narrative_issues: Vec<String>,
}

impl VerificationReport {
    pub fn ok(&self) -> bool {
        self.issues.is_empty()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOL * 1f64.max(a.abs()).max(b.abs())
}

pub fn recompute(m: &Metric) -> Result<Option<f64>, String> {
    match m.formula {
        Formula::PctChange | Formula::Pct | Formula::Per100 | Formula::Ratio => {
            let (Some(n), Some(d)) = (m.numerator, m.denominator) else {
                return Err("missing numerator or denominator".into());
            };
            if d <= 0.0 {
                return Err("invalid or non-positive denominator".into());
            }
            let r = n / d;
            Ok(Some(match m.formula {
                Formula::PctChange => 100.0 * (r - 1.0),
                Formula::Ratio => r,
                _ => 100.0 * r,
            }))
        }
        Formula::Mean => {
            if m.components.is_empty() {
                return Err("mean without components".into());
            }
            Ok(Some(m.components.iter().sum::<f64>() / m.components.len() as f64))
        }
        Formula::WeightedScore => {
            if m.components.len() != m.weights.len() || !close(m.weights.iter().sum(), 1.0) {
                return Err("weights must match components and sum to 1".into());
            }
            if m.components.iter().any(|c| *c < -TOL || *c > 1.0 + TOL) {
                return Err("score component outside [0, 1]".into());
            }
            Ok(Some(100.0 * m.weights.iter().zip(&m.components).map(|(w, c)| w * c).sum::<f64>()))
        }
        Formula::Identity => Ok(m.numerator),
    }
}

pub fn verify_evidence(ev: &Evidence, store: &Store, report: &mut VerificationReport) {
    let cfg = config();
    let at = &ev.evidence_id;
    if ev.dataset_version != store.dataset_version {
        report.issues.push(format!("{at}: dataset version mismatch"));
    }
    if ev.metric_version != cfg.metric_version {
        report.issues.push(format!("{at}: metric version mismatch"));
    }
    if ev.candidate && ev.eligibility != Eligibility::Eligible {
        report.issues.push(format!("{at}: candidate without eligibility"));
    }
    if ev.eligibility == Eligibility::Suppressed && (!ev.metrics.is_empty() || !ev.series.is_empty()) {
        report.issues.push(format!("{at}: suppressed evidence discloses values"));
    }
    let w = store.windows;
    if ev.windows.get("current").is_some_and(|c| *c != w.current_str()) {
        report.issues.push(format!("{at}: current window mismatch"));
    }
    if ev.windows.get("reference").is_some_and(|r| *r != w.reference_str()) {
        report.issues.push(format!("{at}: reference window mismatch"));
    }
    for m in &ev.metrics {
        report.checked_metrics += 1;
        if !m.value.is_finite() {
            report.issues.push(format!("{at}.{}: non-finite value", m.name));
            continue;
        }
        match recompute(m) {
            Err(e) => report.issues.push(format!("{at}.{}: {e}", m.name)),
            Ok(Some(expected)) if !close(expected, m.value) => {
                report.issues.push(format!("{at}.{}: value {} != recomputed {expected}", m.name, m.value))
            }
            _ => {}
        }
        if BOUNDED_PCT.contains(&m.name.as_str()) && !(-TOL..=100.0 + TOL).contains(&m.value) {
            report.issues.push(format!("{at}.{}: impossible proportion {}", m.name, m.value));
        }
    }
    independent(ev, store, report);
}

fn window_total(rows: &[&Row], window: &[String; 2], external_only: bool) -> f64 {
    let (Some(lo), Some(hi)) = (parse_month(&window[0]), parse_month(&window[1])) else { return f64::NAN };
    rows.iter()
        .filter(|r| r.month >= lo && r.month <= hi)
        .filter(|r| !external_only || r.seller_region != r.buyer_region)
        .map(|r| r.net_amount)
        .sum()
}

fn independent(ev: &Evidence, store: &Store, report: &mut VerificationReport) {
    if ev.eligibility != Eligibility::Eligible || ev.region == "ALL" {
        return;
    }
    let seg: Vec<&Row> = store
        .rows_for_verifier()
        .iter()
        .filter(|r| r.buyer_region == ev.region && r.category == ev.category)
        .collect();
    let mut checks: Vec<(String, Option<f64>, f64)> = Vec::new();
    if let (Some(vg), Some(cur), Some(rf)) = (ev.metric("value_growth"), ev.windows.get("current"), ev.windows.get("reference")) {
        checks.push(("value_growth.numerator".into(), vg.numerator, window_total(&seg, cur, false)));
        checks.push(("value_growth.denominator".into(), vg.denominator, window_total(&seg, rf, false)));
    }
    if let (Some(es), Some(cur)) = (ev.metric("external_share"), ev.windows.get("current")) {
        checks.push(("external_share.numerator".into(), es.numerator, window_total(&seg, cur, true)));
        checks.push(("external_share.denominator".into(), es.denominator, window_total(&seg, cur, false)));
    }
    for (name, got, want) in checks {
        report.independent_checks += 1;
        if got.map_or(true, |g| (g - want).abs() > 0.01 + 1e-9 * want.abs()) {
            report.issues.push(format!("{}.{name}: {got:?} differs from independent recompute {want}", ev.evidence_id));
        }
    }
}

fn number_rx() -> &'static FancyRegex {
    static R: OnceLock<FancyRegex> = OnceLock::new();
    R.get_or_init(|| {
        FancyRegex::new(r"(?<![A-Za-z0-9-])\d{1,3}(?:,\d{3})+(?:\.\d+)?|(?<![A-Za-z0-9-])\d+(?:\.\d+)?").unwrap()
    })
}

fn evid_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"EV-[A-Z]{3}-(?:[A-Z]{2}|ALLALL)-[0-9A-F]{6}").unwrap())
}

fn round_to(x: f64, d: i32) -> f64 {
    let f = 10f64.powi(d);
    (x * f).round() / f
}

pub fn allowed_numbers(evidence: &[&Evidence]) -> Vec<f64> {
    let mut vals: Vec<f64> = vec![12.0, 100.0];
    for ev in evidence {
        for m in &ev.metrics {
            let xs = [Some(m.value), m.numerator, m.denominator].into_iter().flatten().chain(m.components.iter().copied());
            for x in xs {
                vals.extend([round_to(x, 0), round_to(x, 1), round_to(x, 2)]);
            }
        }
        for w in ev.windows.values() {
            for s in w {
                if let Ok(y) = s[..4.min(s.len())].parse::<f64>() {
                    vals.push(y);
                }
            }
        }
    }
    vals.extend(config().thresholds());
    vals
}

pub fn verify_narrative(narrative: &Narrative, cited: &[&Evidence], report: &mut VerificationReport) {
    let known: BTreeSet<&str> = cited.iter().map(|e| e.evidence_id.as_str()).collect();
    let allowed = allowed_numbers(cited);
    for f in &narrative.findings {
        for id in &f.evidence_ids {
            if !known.contains(id.as_str()) {
                report.issues.push(format!("narrative cites unknown evidence id {id:?}"));
            }
        }
    }
    let mut texts = vec![narrative.summary.clone()];
    texts.extend(narrative.next_steps.iter().cloned());
    texts.extend(narrative.findings.iter().map(|f| format!("{} {}", f.interpretation, f.uncertainty)));
    for text in texts {
        report.narrative_checks += 1;
        for m in evid_rx().find_iter(&text) {
            if !known.contains(m.as_str()) {
                report.issues.push(format!("narrative mentions unknown evidence id {:?}", m.as_str()));
            }
        }
        let stripped = evid_rx().replace_all(&text, " ");
        for m in number_rx().find_iter(&stripped).flatten() {
            let token = m.as_str();
            let Ok(x) = token.replace(',', "").parse::<f64>() else { continue };
            if !allowed.iter().any(|a| (x - a).abs() <= 0.051) {
                report.issues.push(format!("narrative contains unverified number {token:?}"));
            }
        }
    }
}
