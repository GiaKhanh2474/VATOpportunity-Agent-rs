use crate::config::{config, taxonomy};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const DETECTION_TOOLS: [&str; 4] = ["detect_emerging", "detect_untapped", "detect_seasonal", "rank_blue_ocean"];
pub const ALL_TOOLS: [&str; 6] = [
    "get_coverage", "detect_emerging", "detect_untapped", "detect_seasonal", "rank_blue_ocean", "inspect_evidence",
];
pub const INTENTS: [&str; 5] = ["opportunity_search", "coverage", "inspect_evidence", "refuse", "clarify"];
pub const RANKINGS: [&str; 5] =
    ["default", "growth_desc", "external_share_desc", "seasonal_index_desc", "blue_ocean_score_desc"];
pub const COMBINES: [&str; 2] = ["intersection", "union"];
pub const PERIOD: &str = "latest_complete_12m";

pub fn signal_of_tool(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "detect_emerging" => "emerging",
        "detect_untapped" => "untapped",
        "detect_seasonal" => "seasonal",
        "rank_blue_ocean" => "blue_ocean",
        _ => return None,
    })
}

pub fn default_ranking(tool: &str) -> &'static str {
    match tool {
        "detect_emerging" => "growth_desc",
        "detect_untapped" => "external_share_desc",
        "detect_seasonal" => "seasonal_index_desc",
        "rank_blue_ocean" => "blue_ocean_score_desc",
        _ => "default",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub intent: String,
    pub tools: Vec<String>,
    pub regions: Vec<String>,
    pub categories: Vec<String>,
    pub period: String,
    pub combine: String,
    pub ranking: String,
    pub top_k: usize,
    pub include_sensitivity: bool,
    pub evidence_id: String,
    pub clarification: String,
    pub refusal_reason: String,
    pub assumptions: Vec<String>,
}

impl Plan {
    pub fn new(intent: &str) -> Self {
        Plan {
            intent: intent.into(),
            tools: vec![],
            regions: vec![],
            categories: vec![],
            period: PERIOD.into(),
            combine: "intersection".into(),
            ranking: "default".into(),
            top_k: config().agent.top_k_default,
            include_sensitivity: false,
            evidence_id: String::new(),
            clarification: String::new(),
            refusal_reason: String::new(),
            assumptions: vec![],
        }
    }

    pub fn with_tools(mut self, tools: &[&str]) -> Self {
        self.tools = tools.iter().map(|t| t.to_string()).collect();
        self
    }

    pub fn detection_tools(&self) -> Vec<&str> {
        self.tools.iter().map(|t| t.as_str()).filter(|t| DETECTION_TOOLS.contains(t)).collect()
    }
}

fn normalize_region(raw: &str) -> String {
    let s = raw.trim();
    let s = s.strip_prefix("Region ").or_else(|| s.strip_prefix("region ")).unwrap_or(s);
    s.trim().to_uppercase()
}

fn normalize_category(raw: &str) -> String {
    let s = raw.trim();
    let s = s.strip_prefix("Category ").or_else(|| s.strip_prefix("category ")).unwrap_or(s).trim();
    let tax = taxonomy();
    if let Some((code, _)) = tax.categories.iter().find(|(_, c)| c.name.eq_ignore_ascii_case(s)) {
        return code.clone();
    }
    let head = s.split(['–', '-', ' ']).next().unwrap_or(s).trim();
    head.to_uppercase()
}

pub fn validate(mut plan: Plan) -> Result<Plan, Vec<String>> {
    let tax = taxonomy();
    let budget = config().agent.max_tool_calls;
    let mut errors = Vec::new();
    if !INTENTS.contains(&plan.intent.as_str()) {
        errors.push(format!("intent: '{}' is not one of {:?}", plan.intent, INTENTS));
    }
    let bad: Vec<&String> = plan.tools.iter().filter(|t| !ALL_TOOLS.contains(&t.as_str())).collect();
    if !bad.is_empty() {
        errors.push(format!("tools: unknown tool(s) {bad:?}; allowed: {ALL_TOOLS:?}"));
    }
    let mut uniq = plan.tools.clone();
    uniq.sort();
    uniq.dedup();
    if uniq.len() != plan.tools.len() {
        errors.push("tools: duplicate tools".into());
    }
    plan.regions = plan.regions.iter().map(|r| normalize_region(r)).collect();
    plan.regions.sort();
    plan.regions.dedup();
    let bad: Vec<&String> = plan.regions.iter().filter(|r| !tax.regions.contains_key(*r)).collect();
    if !bad.is_empty() {
        errors.push(format!("regions: unknown region code(s) {bad:?}; allowed: {:?}", tax.region_codes()));
    }
    plan.categories = plan.categories.iter().map(|c| normalize_category(c)).collect();
    plan.categories.sort();
    plan.categories.dedup();
    let bad: Vec<&String> = plan.categories.iter().filter(|c| !tax.categories.contains_key(*c)).collect();
    if !bad.is_empty() {
        errors.push(format!("categories: unknown category code(s) {bad:?}; allowed: {:?}", tax.category_codes()));
    }
    if plan.period != PERIOD {
        errors.push(format!("period: only '{PERIOD}' is supported"));
    }
    if !COMBINES.contains(&plan.combine.as_str()) {
        errors.push(format!("combine: must be one of {COMBINES:?}"));
    }
    if !RANKINGS.contains(&plan.ranking.as_str()) {
        errors.push(format!("ranking: must be one of {RANKINGS:?}"));
    }
    if !(1..=10).contains(&plan.top_k) {
        errors.push("top_k: must be between 1 and 10".into());
    }
    if plan.tools.len() > budget {
        errors.push(format!("plan: uses {} tools; budget is {budget}", plan.tools.len()));
    }
    let intent = plan.intent.as_str();
    if intent == "opportunity_search" && plan.detection_tools().is_empty() {
        errors.push("plan: opportunity_search needs at least one detection tool".into());
    }
    if intent == "inspect_evidence" && (plan.evidence_id.is_empty() || plan.tools != ["inspect_evidence"]) {
        errors.push("plan: inspect_evidence needs evidence_id and tools == ['inspect_evidence']".into());
    }
    if (intent == "refuse" || intent == "clarify") && !plan.tools.is_empty() {
        errors.push(format!("plan: intent {intent} must not call tools"));
    }
    if intent == "refuse" && plan.refusal_reason.trim().is_empty() {
        errors.push("plan: refuse needs refusal_reason".into());
    }
    if intent == "clarify" && plan.clarification.trim().is_empty() {
        errors.push("plan: clarify needs clarification".into());
    }
    if intent == "coverage" && plan.tools != ["get_coverage"] {
        errors.push("plan: coverage intent uses exactly ['get_coverage']".into());
    }
    if errors.is_empty() {
        Ok(plan)
    } else {
        Err(errors)
    }
}

fn str_field(raw: &Value, key: &str, errors: &mut Vec<String>) -> Option<String> {
    match raw.get(key) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            errors.push(format!("{key}: expected a string"));
            None
        }
    }
}

fn list_field(raw: &Value, key: &str, errors: &mut Vec<String>) -> Vec<String> {
    match raw.get(key) {
        None | Some(Value::Null) => vec![],
        Some(Value::String(s)) if s.is_empty() => vec![],
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(a)) => {
            let mut out = Vec::new();
            for v in a {
                match v.as_str() {
                    Some(s) => out.push(s.to_string()),
                    None => errors.push(format!("{key}: expected a list of strings")),
                }
            }
            out
        }
        Some(_) => {
            errors.push(format!("{key}: expected a list of strings"));
            vec![]
        }
    }
}

pub fn from_json(raw: &Value) -> Result<Plan, Vec<String>> {
    let mut errors = Vec::new();
    if !raw.is_object() {
        return Err(vec!["plan: expected a JSON object".into()]);
    }
    let Some(intent) = str_field(raw, "intent", &mut errors) else {
        errors.push("intent: field required".into());
        return Err(errors);
    };
    let mut plan = Plan::new(&intent);
    plan.tools = list_field(raw, "tools", &mut errors);
    plan.regions = list_field(raw, "regions", &mut errors);
    plan.categories = list_field(raw, "categories", &mut errors);
    plan.assumptions = list_field(raw, "assumptions", &mut errors);
    if let Some(p) = str_field(raw, "period", &mut errors).filter(|p| !p.is_empty()) {
        plan.period = p;
    }
    if let Some(c) = str_field(raw, "combine", &mut errors).filter(|c| !c.is_empty()) {
        plan.combine = c;
    }
    if let Some(r) = str_field(raw, "ranking", &mut errors).filter(|r| !r.is_empty()) {
        plan.ranking = r;
    }
    plan.evidence_id = str_field(raw, "evidence_id", &mut errors).unwrap_or_default().trim().to_string();
    plan.clarification = str_field(raw, "clarification", &mut errors).unwrap_or_default();
    plan.refusal_reason = str_field(raw, "refusal_reason", &mut errors).unwrap_or_default();
    match raw.get("top_k") {
        None | Some(Value::Null) => {}
        Some(v) => match v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0).map(|f| f as u64)) {
            Some(k) => plan.top_k = k as usize,
            None => errors.push("top_k: expected an integer".into()),
        },
    }
    match raw.get("include_sensitivity") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => plan.include_sensitivity = *b,
        Some(_) => errors.push("include_sensitivity: expected a boolean".into()),
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    validate(plan)
}

pub const EVIDENCE_ID_MAX_CHARS: usize = 24;
pub const FREE_TEXT_MAX_CHARS: usize = 160;

pub fn json_schema() -> Value {
    let tax = taxonomy();
    let (regions, categories) = (tax.region_codes(), tax.category_codes());
    json!({
        "type": "object",
        "properties": {
            "intent": {"type": "string", "enum": INTENTS},
            "tools": {"type": "array", "maxItems": ALL_TOOLS.len(), "items": {"type": "string", "enum": ALL_TOOLS}},
            "regions": {"type": "array", "maxItems": regions.len(), "items": {"type": "string", "enum": regions}},
            "categories": {"type": "array", "maxItems": categories.len(),
                           "items": {"type": "string", "enum": categories}},
            "combine": {"type": "string", "enum": COMBINES},
            "top_k": {"type": "integer"},
            "include_sensitivity": {"type": "boolean"},
            "evidence_id": {"type": "string", "maxLength": EVIDENCE_ID_MAX_CHARS},
            "clarification": {"type": "string", "maxLength": FREE_TEXT_MAX_CHARS},
            "refusal_reason": {"type": "string", "maxLength": FREE_TEXT_MAX_CHARS}
        },
        "required": ["intent", "tools", "regions", "categories", "combine", "top_k", "include_sensitivity",
                     "evidence_id", "clarification", "refusal_reason"],
        "additionalProperties": false
    })
}
