use crate::config::taxonomy;
use crate::generator::{sha256_hex, COLUMNS};
use crate::months::{self, Month};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("Missing required columns: {0}")]
    Schema(String),
    #[error("cannot read {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),
}

#[derive(Debug, Clone, Default)]
pub struct RawRecord {
    pub invoice_id: String,
    pub line_id: String,
    pub invoice_date: String,
    pub buyer_id: String,
    pub seller_id: String,
    pub buyer_region: String,
    pub seller_region: String,
    pub product_category: String,
    pub quantity: String,
    pub net_amount: String,
    pub vat_rate: String,
    pub vat_amount: String,
    pub status: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Status {
    Valid,
    Credit,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub invoice_id: String,
    pub line_id: String,
    pub month: Month,
    pub buyer_id: String,
    pub seller_id: String,
    pub buyer_region: String,
    pub seller_region: String,
    pub category: String,
    pub quantity: f64,
    pub net_amount: f64,
    pub status: Status,
}

#[derive(Debug, Clone, Serialize)]
pub struct QaReport {
    pub dataset_version: String,
    pub total_rows: usize,
    pub eligible_rows: usize,
    pub excluded: Vec<(String, usize)>,
    pub first_month: String,
    pub last_month: String,
    pub n_months: usize,
    pub regions: Vec<String>,
    pub categories: Vec<String>,
    pub eligible_invoices: usize,
    pub credit_lines: usize,
}

impl QaReport {
    pub fn excluded_total(&self) -> usize {
        self.excluded.iter().map(|(_, n)| n).sum()
    }
}

pub fn file_version(bytes: &[u8]) -> String {
    format!("ds-{}", &sha256_hex(bytes)[..12])
}

fn bump(excluded: &mut Vec<(String, usize)>, reason: &str) {
    match excluded.iter_mut().find(|(r, _)| r == reason) {
        Some((_, n)) => *n += 1,
        None => excluded.push((reason.to_string(), 1)),
    }
}

pub fn validate(raw: Vec<RawRecord>, dataset_version: &str) -> (Vec<Row>, QaReport) {
    let tax = taxonomy();
    let total = raw.len();
    let mut excluded: Vec<(String, usize)> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut rows = Vec::with_capacity(total);

    for r in raw {
        if !seen.insert((r.invoice_id.clone(), r.line_id.clone())) {
            bump(&mut excluded, "duplicate_key");
            continue;
        }
        let Some(month) = months::parse_date_month(r.invoice_date.trim()) else {
            bump(&mut excluded, "invalid_date");
            continue;
        };
        if !tax.categories.contains_key(&r.product_category) {
            bump(&mut excluded, "unknown_category");
            continue;
        }
        if !tax.statuses.iter().any(|s| s == &r.status) {
            bump(&mut excluded, "unknown_status");
            continue;
        }
        let br = r.buyer_region.trim().to_string();
        let sr = r.seller_region.trim().to_string();
        if br.is_empty() || sr.is_empty() {
            bump(&mut excluded, "missing_region");
            continue;
        }
        if !tax.regions.contains_key(&br) || !tax.regions.contains_key(&sr) {
            bump(&mut excluded, "unknown_region");
            continue;
        }
        let (Ok(net), Ok(qty)) = (r.net_amount.trim().parse::<f64>(), r.quantity.trim().parse::<f64>()) else {
            bump(&mut excluded, "non_numeric_amount");
            continue;
        };
        if !net.is_finite() || !qty.is_finite() {
            bump(&mut excluded, "non_numeric_amount");
            continue;
        }
        if (r.status == "valid" && net <= 0.0) || (r.status == "credit" && net >= 0.0) {
            bump(&mut excluded, "inconsistent_sign");
            continue;
        }
        if r.status == "cancelled" {
            bump(&mut excluded, "cancelled");
            continue;
        }
        let status = if r.status == "credit" { Status::Credit } else { Status::Valid };
        rows.push(Row {
            invoice_id: r.invoice_id,
            line_id: r.line_id,
            month,
            buyer_id: r.buyer_id,
            seller_id: r.seller_id,
            buyer_region: br,
            seller_region: sr,
            category: r.product_category,
            quantity: qty,
            net_amount: net,
            status,
        });
    }

    let months_set: BTreeSet<Month> = rows.iter().map(|r| r.month).collect();
    let regions: BTreeSet<String> = rows.iter().map(|r| r.buyer_region.clone()).collect();
    let categories: BTreeSet<String> = rows.iter().map(|r| r.category.clone()).collect();
    let invoices: HashSet<&str> =
        rows.iter().filter(|r| r.status == Status::Valid).map(|r| r.invoice_id.as_str()).collect();
    let report = QaReport {
        dataset_version: dataset_version.to_string(),
        total_rows: total,
        eligible_rows: rows.len(),
        excluded,
        first_month: months_set.first().map(|m| months::month_str(*m)).unwrap_or_default(),
        last_month: months_set.last().map(|m| months::month_str(*m)).unwrap_or_default(),
        n_months: months_set.len(),
        regions: regions.into_iter().collect(),
        categories: categories.into_iter().collect(),
        eligible_invoices: invoices.len(),
        credit_lines: rows.iter().filter(|r| r.status == Status::Credit).count(),
    };
    (rows, report)
}

pub fn parse_csv(bytes: &[u8]) -> Result<Vec<RawRecord>, DataError> {
    let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(bytes);
    let headers = rdr.headers()?.clone();
    let idx: BTreeMap<&str, usize> = headers.iter().enumerate().map(|(i, h)| (h, i)).collect();
    let missing: Vec<&str> = COLUMNS.iter().copied().filter(|c| !idx.contains_key(c)).collect();
    if !missing.is_empty() {
        return Err(DataError::Schema(missing.join(", ")));
    }
    let col = |name: &str| idx[name];
    let ix: Vec<usize> = COLUMNS.iter().map(|c| col(c)).collect();
    let mut out = Vec::new();
    for rec in rdr.records() {
        let rec = rec?;
        let g = |k: usize| rec.get(ix[k]).unwrap_or("").to_string();
        out.push(RawRecord {
            invoice_id: g(0),
            line_id: g(1),
            invoice_date: g(2),
            buyer_id: g(3),
            seller_id: g(4),
            buyer_region: g(5),
            seller_region: g(6),
            product_category: g(7),
            quantity: g(8),
            net_amount: g(9),
            vat_rate: g(10),
            vat_amount: g(11),
            status: g(12),
        });
    }
    Ok(out)
}

pub fn load_csv(path: &Path) -> Result<(Vec<Row>, QaReport), DataError> {
    let bytes = std::fs::read(path)
        .map_err(|e| DataError::Io { path: path.display().to_string(), source: e })?;
    let raw = parse_csv(&bytes)?;
    Ok(validate(raw, &file_version(&bytes)))
}
