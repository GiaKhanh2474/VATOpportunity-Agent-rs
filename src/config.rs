use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const SYNTHETIC_BANNER: &str = "SYNTHETIC DATA — DEMONSTRATION ONLY";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricsConfig {
    pub metric_version: String,
    pub windows: WindowsCfg,
    pub privacy: PrivacyCfg,
    pub volume: VolumeCfg,
    pub emerging: EmergingCfg,
    pub untapped: UntappedCfg,
    pub seasonal: SeasonalCfg,
    pub blue_ocean: BlueOceanCfg,
    pub agent: AgentCfg,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowsCfg {
    pub current_months: i32,
    pub reference_months: i32,
    pub seasonal_training_years: i32,
    pub seasonal_holdout_years: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrivacyCfg {
    pub min_buyers: usize,
    pub min_sellers: usize,
    pub min_component_units: usize,
    pub dominance_top_n: usize,
    pub dominance_k_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VolumeCfg {
    pub min_invoices_per_window: usize,
    pub max_credit_share_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmergingCfg {
    pub min_value_growth_pct: f64,
    pub min_count_growth_pct: f64,
    pub min_persistence: usize,
    pub spike_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UntappedCfg {
    pub min_external_share_pct: f64,
    pub min_peers: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeasonalCfg {
    pub min_index: f64,
    pub min_year_index: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueOceanCfg {
    pub min_peers: usize,
    pub min_score: f64,
    pub weights: BlueWeights,
    pub sensitivity_delta: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlueWeights {
    pub volume: f64,
    pub growth: f64,
    pub inverse_density: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentCfg {
    pub max_tool_calls: usize,
    pub time_budget_seconds: u64,
    pub max_plan_corrections: usize,
    pub max_tool_retries: usize,
    pub top_k_default: usize,
}

impl MetricsConfig {
    pub fn thresholds(&self) -> Vec<f64> {
        let e = &self.emerging;
        let u = &self.untapped;
        let s = &self.seasonal;
        let b = &self.blue_ocean;
        vec![
            e.min_value_growth_pct,
            e.min_count_growth_pct,
            e.min_persistence as f64,
            e.spike_ratio,
            u.min_external_share_pct,
            u.min_peers as f64,
            s.min_index,
            s.min_year_index,
            b.min_peers as f64,
            b.min_score,
            b.sensitivity_delta,
            b.weights.volume,
            b.weights.growth,
            b.weights.inverse_density,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryInfo {
    pub name: String,
    pub unit: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Taxonomy {
    pub regions: BTreeMap<String, String>,
    pub categories: BTreeMap<String, CategoryInfo>,
    pub currency: String,
    pub statuses: Vec<String>,
}

impl Taxonomy {
    pub fn region_codes(&self) -> Vec<String> {
        self.regions.keys().cloned().collect()
    }
    pub fn category_codes(&self) -> Vec<String> {
        self.categories.keys().cloned().collect()
    }
}

pub fn on_vercel() -> bool {
    std::env::var("VERCEL").map(|v| !v.is_empty()).unwrap_or(false)
}

pub fn root() -> PathBuf {
    if let Ok(r) = std::env::var("VATOPP_ROOT") {
        return PathBuf::from(r);
    }
    let has_config = |dir: &Path| dir.join("config").join("metrics.yaml").exists();
    let candidates = [
        std::env::current_dir().ok(),
        std::env::var("LAMBDA_TASK_ROOT").ok().map(PathBuf::from),
        std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)),
    ];
    for dir in candidates.into_iter().flatten() {
        if has_config(&dir) {
            return dir;
        }
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn default_dataset() -> PathBuf {
    root().join("data").join("synthetic_vat_invoices.csv")
}

fn read_yaml<T: for<'de> Deserialize<'de>>(path: &Path) -> T {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    serde_yaml::from_str(&text).unwrap_or_else(|e| panic!("invalid YAML in {}: {e}", path.display()))
}

static CONFIG: OnceLock<MetricsConfig> = OnceLock::new();
static TAXONOMY: OnceLock<Taxonomy> = OnceLock::new();

pub fn config() -> &'static MetricsConfig {
    CONFIG.get_or_init(|| read_yaml(&root().join("config").join("metrics.yaml")))
}

pub fn taxonomy() -> &'static Taxonomy {
    TAXONOMY.get_or_init(|| read_yaml(&root().join("config").join("taxonomy.yaml")))
}

pub fn region_label(code: &str) -> String {
    taxonomy().regions.get(code).cloned().unwrap_or_else(|| code.to_string())
}

pub fn category_label(code: &str) -> String {
    match taxonomy().categories.get(code) {
        Some(c) => format!("Category {code} – {}", c.name),
        None => code.to_string(),
    }
}

pub fn segment_label(region: &str, category: &str) -> String {
    format!("{} · {}", region_label(region), category_label(category))
}
