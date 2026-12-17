use crate::config::config;
use crate::data_io::{load_csv, DataError, QaReport, Row, Status};
use crate::months::{self, Month};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

pub type Seg = (String, String);

#[derive(Debug, Clone, Default, Serialize)]
pub struct SegStats {
    pub value: f64,
    pub gross_valid_value: f64,
    pub credit_value: f64,
    pub invoices: usize,
    pub buyers: usize,
    pub sellers: usize,
    pub local_sellers: usize,
    pub local_value: f64,
    pub external_value: f64,
    pub quantity: f64,
    pub active_months: usize,
    pub top_n_share_pct: Option<f64>,
    pub hhi: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct MonthAgg {
    pub value: f64,
    pub invoices: usize,
    pub quantity: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Windows {
    pub as_of: Month,
    pub current: (Month, Month),
    pub reference: (Month, Month),
}

impl Windows {
    pub fn current_str(&self) -> [String; 2] {
        [months::month_str(self.current.0), months::month_str(self.current.1)]
    }
    pub fn reference_str(&self) -> [String; 2] {
        [months::month_str(self.reference.0), months::month_str(self.reference.1)]
    }
}

pub type WindowTable = Arc<HashMap<Seg, SegStats>>;
pub type MonthlyTable = Arc<HashMap<Seg, BTreeMap<Month, MonthAgg>>>;

pub struct Store {
    pub qa: QaReport,
    pub source: String,
    pub dataset_version: String,
    pub windows: Windows,
    rows: Vec<Row>,
    window_cache: Mutex<HashMap<(Month, Month), WindowTable>>,
    monthly_cache: OnceLock<MonthlyTable>,
}

impl Store {
    pub fn new(rows: Vec<Row>, qa: QaReport, source: &str) -> Self {
        let cfg = &config().windows;
        let as_of = months::parse_month(&qa.last_month).unwrap_or(0);
        let windows = Windows {
            as_of,
            current: (as_of - cfg.current_months + 1, as_of),
            reference: (as_of - cfg.current_months - cfg.reference_months + 1, as_of - cfg.current_months),
        };
        Store {
            dataset_version: qa.dataset_version.clone(),
            qa,
            source: source.to_string(),
            windows,
            rows,
            window_cache: Mutex::new(HashMap::new()),
            monthly_cache: OnceLock::new(),
        }
    }

    pub fn from_csv(path: &Path) -> Result<Self, DataError> {
        let (rows, qa) = load_csv(path)?;
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        Ok(Store::new(rows, qa, &name))
    }

    pub fn first_month(&self) -> Month {
        months::parse_month(&self.qa.first_month).unwrap_or(0)
    }

    pub(crate) fn rows_for_verifier(&self) -> &[Row] {
        &self.rows
    }

    pub fn window_stats(&self, start: Month, end: Month) -> WindowTable {
        if let Some(t) = self.window_cache.lock().unwrap().get(&(start, end)) {
            return t.clone();
        }
        let table = Arc::new(compute_window(&self.rows, start, end, config().privacy.dominance_top_n));
        self.window_cache.lock().unwrap().insert((start, end), table.clone());
        table
    }

    pub fn monthly(&self) -> MonthlyTable {
        self.monthly_cache.get_or_init(|| Arc::new(compute_monthly(&self.rows))).clone()
    }
}

#[derive(Default)]
struct Acc<'a> {
    st: SegStats,
    invoices: HashSet<&'a str>,
    buyers: HashSet<&'a str>,
    sellers: HashSet<&'a str>,
    local_sellers: HashSet<&'a str>,
    months: HashSet<Month>,
    seller_value: HashMap<&'a str, f64>,
}

fn compute_window(rows: &[Row], start: Month, end: Month, top_n: usize) -> HashMap<Seg, SegStats> {
    let mut acc: HashMap<Seg, Acc> = HashMap::new();
    for r in rows.iter().filter(|r| r.month >= start && r.month <= end) {
        let a = acc.entry((r.buyer_region.clone(), r.category.clone())).or_default();
        let local = r.seller_region == r.buyer_region;
        a.st.value += r.net_amount;
        a.st.quantity += r.quantity;
        a.months.insert(r.month);
        if local {
            a.st.local_value += r.net_amount;
        } else {
            a.st.external_value += r.net_amount;
        }
        match r.status {
            Status::Valid => {
                a.st.gross_valid_value += r.net_amount;
                a.invoices.insert(&r.invoice_id);
                a.buyers.insert(&r.buyer_id);
                a.sellers.insert(&r.seller_id);
                if local {
                    a.local_sellers.insert(&r.seller_id);
                }
                *a.seller_value.entry(&r.seller_id).or_default() += r.net_amount;
            }
            Status::Credit => a.st.credit_value -= r.net_amount,
        }
    }
    acc.into_iter()
        .map(|(k, a)| {
            let mut st = a.st;
            st.invoices = a.invoices.len();
            st.buyers = a.buyers.len();
            st.sellers = a.sellers.len();
            st.local_sellers = a.local_sellers.len();
            st.active_months = a.months.len();
            let mut sv: Vec<(&str, f64)> = a.seller_value.into_iter().collect();
            sv.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap().then_with(|| x.0.cmp(y.0)));
            let tot: f64 = sv.iter().map(|(_, v)| v).sum();
            if !sv.is_empty() && tot > 0.0 {
                let top: f64 = sv.iter().take(top_n).map(|(_, v)| v).sum();
                st.top_n_share_pct = Some(100.0 * top / tot);
                st.hhi = Some(10000.0 * sv.iter().map(|(_, v)| (v / tot).powi(2)).sum::<f64>());
            }
            (k, st)
        })
        .collect()
}

fn compute_monthly(rows: &[Row]) -> HashMap<Seg, BTreeMap<Month, MonthAgg>> {
    let mut out: HashMap<Seg, BTreeMap<Month, MonthAgg>> = HashMap::new();
    let mut inv: HashMap<(Seg, Month), HashSet<&str>> = HashMap::new();
    for r in rows {
        let seg = (r.buyer_region.clone(), r.category.clone());
        let m = out.entry(seg.clone()).or_default().entry(r.month).or_default();
        m.value += r.net_amount;
        m.quantity += r.quantity;
        if r.status == Status::Valid {
            inv.entry((seg, r.month)).or_default().insert(&r.invoice_id);
        }
    }
    for ((seg, month), set) in inv {
        if let Some(m) = out.get_mut(&seg).and_then(|s| s.get_mut(&month)) {
            m.invoices = set.len();
        }
    }
    out
}

pub fn seg(region: &str, category: &str) -> Seg {
    (region.to_string(), category.to_string())
}
