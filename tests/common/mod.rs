#![allow(dead_code)]

use vatopp::data_io::{validate, RawRecord};
use vatopp::evidence::{Evidence, ToolResult};
use vatopp::store::Store;

pub fn months(year: i32) -> Vec<String> {
    (1..=12).map(|m| format!("{year}-{m:02}")).collect()
}

#[derive(Clone)]
pub struct Spec {
    pub start: usize,
    pub n_buyers: usize,
    pub n_sellers: usize,
    pub seller_region: Option<String>,
    pub seller_prefix: Option<String>,
    pub status: String,
    pub tag: String,
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            start: 0,
            n_buyers: 12,
            n_sellers: 12,
            seller_region: None,
            seller_prefix: None,
            status: "valid".into(),
            tag: String::new(),
        }
    }
}

pub fn rows(region: &str, category: &str, month: &str, n: usize, amount: f64, spec: &Spec) -> Vec<RawRecord> {
    let sr = spec.seller_region.clone().unwrap_or_else(|| region.to_string());
    let sp = spec.seller_prefix.clone().unwrap_or_else(|| format!("S-{sr}-{category}"));
    (0..n)
        .map(|i| {
            let k = spec.start + i;
            RawRecord {
                invoice_id: format!("INV-{region}{category}{}-{month}-{k:05}", spec.tag),
                line_id: "1".into(),
                invoice_date: format!("{month}-15"),
                buyer_id: format!("B-{region}-{:04}", k % spec.n_buyers),
                seller_id: format!("{sp}{:04}", k % spec.n_sellers),
                buyer_region: region.into(),
                seller_region: sr.clone(),
                product_category: category.into(),
                quantity: "1".into(),
                net_amount: format!("{amount}"),
                vat_rate: "0.13".into(),
                vat_amount: format!("{:.2}", amount * 0.13),
                status: spec.status.clone(),
            }
        })
        .collect()
}

pub fn monthly_rows(region: &str, category: &str, ms: &[String], n: usize, amount: f64, spec: &Spec) -> Vec<RawRecord> {
    let mut out = Vec::new();
    for (idx, m) in ms.iter().enumerate() {
        let s = Spec { start: idx * n, ..spec.clone() };
        out.extend(rows(region, category, m, n, amount, &s));
    }
    out
}

pub fn make_store(records: Vec<RawRecord>) -> Store {
    let (rows, qa) = validate(records, "ds-test");
    Store::new(rows, qa, "fixture")
}

pub fn one<'a>(res: &'a ToolResult, region: &str, category: &str) -> &'a Evidence {
    res.evidence.iter().find(|e| e.region == region && e.category == category).expect("segment evidence")
}

pub fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * b.abs().max(1.0)
}

pub fn dataset_store() -> Store {
    let path = vatopp::config::default_dataset();
    assert!(path.exists(), "run `vatopp generate --seed 42` before the tests");
    Store::from_csv(&path).expect("dataset loads")
}
