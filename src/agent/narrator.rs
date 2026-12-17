use super::prompts::{narrator_schema, NARRATOR_SYSTEM};
use crate::engines::seasonal::peak_months;
use crate::evidence::{Evidence, Formula};
use crate::llm::{LlmBackend, LlmError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const NARRATE_MAX_TOKENS: u32 = 600;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NarrativeFinding {
    pub evidence_ids: Vec<String>,
    pub interpretation: String,
    pub uncertainty: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Narrative {
    pub summary: String,
    pub findings: Vec<NarrativeFinding>,
    pub next_steps: Vec<String>,
}

impl Narrative {
    pub fn message(text: &str) -> Self {
        Narrative { summary: text.into(), findings: vec![], next_steps: vec![] }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub key: String,
    pub label: String,
    pub signals: Vec<String>,
    pub evidence: Vec<Evidence>,
}

pub fn signal_label(tool: &str) -> &'static str {
    match tool {
        "detect_emerging" => "Emerging",
        "detect_untapped" => "Untapped",
        "detect_seasonal" => "Seasonal",
        "rank_blue_ocean" => "Blue-ocean",
        "get_coverage" => "Coverage",
        _ => "Evidence",
    }
}

fn key_metrics(tool: &str) -> &'static [&'static str] {
    match tool {
        "detect_emerging" => &["value_growth", "invoice_growth", "persistence"],
        "detect_untapped" => &["external_share", "local_seller_density", "demand_value"],
        "rank_blue_ocean" => &["score", "value_growth", "supplier_density"],
        "get_coverage" => &["valid_coverage", "months", "segments_eligible", "segments_suppressed", "segments_insufficient"],
        _ => &[],
    }
}

pub fn thousands(x: f64) -> String {
    let neg = x < 0.0;
    let digits = format!("{:.0}", x.abs());
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

pub fn fmt_value(ev: &Evidence, name: &str) -> Option<String> {
    let m = ev.metric(name)?;
    let v = m.value;
    Some(match m.unit.as_str() {
        "%" if m.formula == Formula::PctChange => {
            let arrow = if v > 0.0 { "▲" } else if v < 0.0 { "▼" } else { "" };
            format!("{arrow}{v:+.1}%")
        }
        "%" => format!("{v:.1}%"),
        "CNY" => format!("{} CNY", thousands(v)),
        "months of 12" => format!("{v:.0}/12"),
        "0–100" => format!("{v:.1} / 100"),
        _ if m.formula == Formula::Identity && v.fract() == 0.0 => format!("{} {}", thousands(v), m.unit),
        _ => format!("{v:.2} {}", m.unit),
    })
}

pub fn fmt_metric(ev: &Evidence, name: &str) -> Option<String> {
    let m = ev.metric(name)?;
    Some(format!("{}: {}", m.label, fmt_value(ev, name)?))
}

pub fn key_facts(ev: &Evidence) -> Vec<String> {
    let mut facts: Vec<String> = key_metrics(&ev.tool).iter().filter_map(|n| fmt_metric(ev, n)).collect();
    if ev.tool == "detect_seasonal" {
        for mn in peak_months(ev) {
            facts.extend(fmt_metric(ev, &format!("seasonal_index_{mn}")));
            facts.extend(fmt_metric(ev, &format!("holdout_index_{mn}")));
        }
    }
    facts
}

pub fn deterministic_summary(findings: &[Finding], outcome: &str, message: &str) -> Narrative {
    if outcome != "ANSWERED" {
        return Narrative::message(message);
    }
    let all_coverage = findings.iter().flat_map(|f| f.evidence.iter()).all(|e| e.tool == "get_coverage");
    if let Some(ev) = findings.first().and_then(|f| f.evidence.first()).filter(|_| all_coverage) {
        return Narrative {
            summary: "Coverage and eligibility of the active dataset. Suppressed or insufficient segments are \
                      unavailable, not zero."
                .into(),
            findings: vec![NarrativeFinding {
                evidence_ids: vec![ev.evidence_id.clone()],
                interpretation: key_facts(ev).join("; "),
                uncertainty: "Coverage reflects invoices issued in the dataset, not total activity.".into(),
            }],
            next_steps: vec![],
        };
    }
    let items = findings
        .iter()
        .map(|f| {
            let signals: Vec<&str> = f.evidence.iter().map(|e| signal_label(&e.tool)).collect();
            NarrativeFinding {
                evidence_ids: f.evidence.iter().map(|e| e.evidence_id.clone()).collect(),
                interpretation: format!("{} meets the frozen {} screening rule(s).", f.label, signals.join(" + ")),
                uncertainty: f.evidence.iter().flat_map(|e| e.caveats.first()).next().cloned().unwrap_or_default(),
            }
        })
        .collect();
    Narrative {
        summary: format!(
            "{} segment(s) meet the requested criteria on the active dataset. They are hypotheses for further study, \
             not verified opportunities.",
            findings.len()
        ),
        findings: items,
        next_steps: vec![
            "Check invoicing coverage and price changes for each segment.".into(),
            "Corroborate with capacity, transport-cost and customer evidence before any decision.".into(),
            "Record a reviewer opinion before circulating the brief.".into(),
        ],
    }
}

pub fn llm_payload(question: &str, findings: &[Finding]) -> String {
    let items: Vec<Value> = findings
        .iter()
        .map(|f| {
            json!({
                "segment": f.label,
                "evidence": f.evidence.iter().map(|e| json!({
                    "evidence_id": e.evidence_id,
                    "signal": signal_label(&e.tool),
                    "metrics_named": e.metrics.iter().filter(|m| m.formula != Formula::Identity)
                        .take(6).map(|m| m.label.clone()).collect::<Vec<_>>(),
                    "quality_flags": e.quality_flags,
                    "caveats": e.caveats.iter().take(2).collect::<Vec<_>>(),
                })).collect::<Vec<_>>()
            })
        })
        .collect();
    json!({"question": question, "findings": items}).to_string()
}

fn as_list(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        _ => vec![],
    }
}

pub fn parse_narrative(raw: &Value) -> Result<Narrative, LlmError> {
    let summary = raw
        .get("summary")
        .and_then(|s| s.as_str())
        .ok_or_else(|| LlmError::BadOutput("narrative without summary".into()))?
        .to_string();
    let findings = raw
        .get("findings")
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .map(|f| NarrativeFinding {
                    evidence_ids: as_list(f.get("evidence_ids").or_else(|| f.get("evidence_id"))),
                    interpretation: f.get("interpretation").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                    uncertainty: f.get("uncertainty").and_then(|s| s.as_str()).unwrap_or("").to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Narrative { summary, findings, next_steps: as_list(raw.get("next_steps")) })
}

pub fn llm_narrate(llm: &mut dyn LlmBackend, question: &str, findings: &[Finding]) -> Result<Narrative, LlmError> {
    let raw = llm.structured(NARRATOR_SYSTEM, &llm_payload(question, findings), &narrator_schema(), NARRATE_MAX_TOKENS)?;
    parse_narrative(&raw)
}
