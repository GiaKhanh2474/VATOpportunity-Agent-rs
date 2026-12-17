use crate::config::taxonomy;
use sha1::{Digest, Sha1};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Eligibility {
    #[serde(rename = "ELIGIBLE")]
    Eligible,
    #[serde(rename = "INSUFFICIENT_EVIDENCE")]
    InsufficientEvidence,
    #[serde(rename = "SUPPRESSED")]
    Suppressed,
}

impl Eligibility {
    pub fn as_str(&self) -> &'static str {
        match self {
            Eligibility::Eligible => "ELIGIBLE",
            Eligibility::InsufficientEvidence => "INSUFFICIENT_EVIDENCE",
            Eligibility::Suppressed => "SUPPRESSED",
        }
    }
    pub fn display(&self) -> &'static str {
        match self {
            Eligibility::Eligible => "Eligible",
            Eligibility::InsufficientEvidence => "Unavailable (insufficient evidence)",
            Eligibility::Suppressed => "Suppressed (disclosure control)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolStatus {
    #[serde(rename = "OK")]
    Ok,
    #[serde(rename = "INSUFFICIENT_EVIDENCE")]
    InsufficientEvidence,
    #[serde(rename = "ERROR")]
    Error,
}

impl ToolStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToolStatus::Ok => "OK",
            ToolStatus::InsufficientEvidence => "INSUFFICIENT_EVIDENCE",
            ToolStatus::Error => "ERROR",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Formula {
    PctChange,
    Pct,
    Per100,
    Ratio,
    Identity,
    Mean,
    WeightedScore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metric {
    pub name: String,
    pub label: String,
    pub formula: Formula,
    pub value: f64,
    pub unit: String,
    #[serde(default)]
    pub numerator: Option<f64>,
    #[serde(default)]
    pub denominator: Option<f64>,
    #[serde(default)]
    pub components: Vec<f64>,
    #[serde(default)]
    pub weights: Vec<f64>,
}

impl Metric {
    pub fn new(name: &str, label: &str, formula: Formula, value: f64, unit: &str) -> Self {
        Metric {
            name: name.into(),
            label: label.into(),
            formula,
            value,
            unit: unit.into(),
            numerator: None,
            denominator: None,
            components: vec![],
            weights: vec![],
        }
    }
    pub fn frac(mut self, numerator: f64, denominator: f64) -> Self {
        self.numerator = Some(numerator);
        self.denominator = Some(denominator);
        self
    }
    pub fn comps(mut self, components: Vec<f64>) -> Self {
        self.components = components;
        self
    }
    pub fn weighted(mut self, weights: Vec<f64>) -> Self {
        self.weights = weights;
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceStep {
    pub step: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub evidence_id: String,
    pub tool: String,
    pub dataset_version: String,
    pub metric_version: String,
    pub region: String,
    pub category: String,
    pub windows: BTreeMap<String, [String; 2]>,
    pub eligibility: Eligibility,
    pub candidate: bool,
    pub rank: Option<usize>,
    pub metrics: Vec<Metric>,
    pub quality_flags: Vec<String>,
    pub reasons: Vec<String>,
    pub caveats: Vec<String>,
    pub trace: Vec<TraceStep>,
    pub series: Map<String, Value>,
    pub extra: Map<String, Value>,
}

impl Evidence {
    pub fn new(tool: &str, dataset_version: &str, metric_version: &str, region: &str, category: &str) -> Self {
        Evidence {
            evidence_id: make_evidence_id(tool, dataset_version, metric_version, region, category),
            tool: tool.into(),
            dataset_version: dataset_version.into(),
            metric_version: metric_version.into(),
            region: region.into(),
            category: category.into(),
            windows: BTreeMap::new(),
            eligibility: Eligibility::Eligible,
            candidate: false,
            rank: None,
            metrics: vec![],
            quality_flags: vec![],
            reasons: vec![],
            caveats: vec![],
            trace: vec![],
            series: Map::new(),
            extra: Map::new(),
        }
    }
    pub fn metric(&self, name: &str) -> Option<&Metric> {
        self.metrics.iter().find(|m| m.name == name)
    }
    pub fn value(&self, name: &str) -> Option<f64> {
        self.metric(name).map(|m| m.value)
    }
    pub fn trace(&mut self, query: &str, params: &[String]) {
        self.trace.push(TraceStep { step: query.into(), detail: params.join(" → ") });
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    pub tool: String,
    pub status: ToolStatus,
    pub message: String,
    pub params: Value,
    pub candidates: Vec<String>,
    pub evidence: Vec<Evidence>,
    pub latency_ms: f64,
}

impl ToolResult {
    pub fn error(tool: &str, message: &str, params: Value) -> Self {
        ToolResult {
            tool: tool.into(),
            status: ToolStatus::Error,
            message: message.into(),
            params,
            candidates: vec![],
            evidence: vec![],
            latency_ms: 0.0,
        }
    }
    pub fn by_id(&self, evidence_id: &str) -> Option<&Evidence> {
        self.evidence.iter().find(|e| e.evidence_id == evidence_id)
    }
    pub fn candidate_evidence(&self) -> Vec<&Evidence> {
        self.candidates.iter().filter_map(|id| self.by_id(id)).collect()
    }
}

pub fn tool_code(tool: &str) -> &'static str {
    match tool {
        "get_coverage" => "COV",
        "detect_emerging" => "EMG",
        "detect_untapped" => "UNT",
        "detect_seasonal" => "SEA",
        "rank_blue_ocean" => "BLU",
        _ => "GEN",
    }
}

pub fn tool_of_code(code: &str) -> Option<&'static str> {
    Some(match code {
        "COV" => "get_coverage",
        "EMG" => "detect_emerging",
        "UNT" => "detect_untapped",
        "SEA" => "detect_seasonal",
        "BLU" => "rank_blue_ocean",
        _ => return None,
    })
}

pub fn make_evidence_id(tool: &str, dataset_version: &str, metric_version: &str, region: &str, category: &str) -> String {
    let digest = Sha1::digest(format!("{tool}|{dataset_version}|{metric_version}|{region}|{category}").as_bytes());
    let h: String = digest.iter().take(3).map(|b| format!("{b:02X}")).collect();
    format!("EV-{}-{region}{category}-{h}", tool_code(tool))
}

pub fn scope_segments(regions: &[String], categories: &[String]) -> Vec<(String, String)> {
    let tax = taxonomy();
    let mut rs: Vec<String> = if regions.is_empty() { tax.region_codes() } else { regions.to_vec() };
    let mut cs: Vec<String> = if categories.is_empty() { tax.category_codes() } else { categories.to_vec() };
    rs.sort();
    rs.dedup();
    cs.sort();
    cs.dedup();
    rs.iter().flat_map(|r| cs.iter().map(move |c| (r.clone(), c.clone()))).collect()
}

#[derive(Default)]
pub struct EvidenceRegistry {
    items: HashMap<String, Evidence>,
}

impl EvidenceRegistry {
    pub fn add_result(&mut self, result: &ToolResult) {
        for ev in &result.evidence {
            self.items.insert(ev.evidence_id.clone(), ev.clone());
        }
    }
    pub fn get(&self, evidence_id: &str) -> Option<&Evidence> {
        self.items.get(evidence_id)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}
