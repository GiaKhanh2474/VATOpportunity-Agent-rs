use crate::config::MetricsConfig;
use crate::evidence::Eligibility;
use crate::store::SegStats;

#[derive(Debug, Clone, PartialEq)]
pub struct GateResult {
    pub eligibility: Eligibility,
    pub flags: Vec<String>,
    pub reasons: Vec<String>,
}

impl GateResult {
    pub fn eligible() -> Self {
        GateResult { eligibility: Eligibility::Eligible, flags: vec![], reasons: vec![] }
    }
    pub fn new(eligibility: Eligibility, flag: &str, reason: &str) -> Self {
        GateResult { eligibility, flags: vec![flag.into()], reasons: vec![reason.into()] }
    }
    pub fn ok(&self) -> bool {
        self.eligibility == Eligibility::Eligible
    }
}

pub fn cell_gate(row: Option<&SegStats>, cfg: &MetricsConfig, label: &str) -> GateResult {
    let (priv_, vol) = (&cfg.privacy, &cfg.volume);
    let Some(row) = row else {
        return GateResult::new(
            Eligibility::InsufficientEvidence,
            "NO_DATA",
            &format!("No eligible activity in the {label} window (unavailable, not zero)."),
        );
    };
    if row.buyers < priv_.min_buyers || row.sellers < priv_.min_sellers {
        return GateResult::new(
            Eligibility::Suppressed,
            "SMALL_CELL",
            &format!("Suppressed in the {label} window: below minimum distinct buyer/seller support."),
        );
    }
    if row.top_n_share_pct.is_some_and(|s| s > priv_.dominance_k_pct) {
        return GateResult::new(
            Eligibility::Suppressed,
            "DOMINANCE",
            &format!("Suppressed in the {label} window: a few sellers dominate the cell (dominance rule)."),
        );
    }
    if row.invoices < vol.min_invoices_per_window {
        return GateResult::new(
            Eligibility::InsufficientEvidence,
            "LOW_VOLUME",
            &format!("Too few invoices in the {label} window for a reliable comparison."),
        );
    }
    if row.value <= 0.0 {
        return GateResult::new(
            Eligibility::InsufficientEvidence,
            "NON_POSITIVE_VALUE",
            &format!("Non-positive net value in the {label} window."),
        );
    }
    GateResult::eligible()
}

pub fn combine(results: &[GateResult]) -> GateResult {
    let worst = results.iter().map(|g| g.eligibility).max().unwrap_or(Eligibility::Eligible);
    let mut flags: Vec<String> = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    for g in results {
        for f in &g.flags {
            if !flags.contains(f) {
                flags.push(f.clone());
            }
        }
        for r in &g.reasons {
            if !reasons.contains(r) {
                reasons.push(r.clone());
            }
        }
    }
    GateResult { eligibility: worst, flags, reasons }
}

pub fn safe_total(values: &[Option<f64>], suppressed: &[bool]) -> Option<f64> {
    if suppressed.iter().any(|s| *s) {
        return None;
    }
    Some(values.iter().flatten().sum())
}

pub fn percentile_ranks(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    if n <= 1 {
        return vec![0.5; n];
    }
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| values[a].partial_cmp(&values[b]).unwrap());
    let mut ranks = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && values[idx[j + 1]] == values[idx[i]] {
            j += 1;
        }
        let avg = (i + j) as f64 / 2.0 + 1.0;
        for k in i..=j {
            ranks[idx[k]] = avg;
        }
        i = j + 1;
    }
    ranks.iter().map(|r| (r - 1.0) / (n - 1) as f64).collect()
}

pub fn rank_desc_min(values: &[f64]) -> Vec<usize> {
    values.iter().map(|v| 1 + values.iter().filter(|w| *w > v).count()).collect()
}

pub fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}
