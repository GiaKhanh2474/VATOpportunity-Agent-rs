use crate::agent::orchestrator::RunResult;
use crate::config::{default_dataset, on_vercel, root};
use crate::data_io::{file_version, load_csv, QaReport};
use crate::engines::{blue_ocean, coverage, emerging, seasonal, untapped};
use crate::evidence::{Evidence, ToolResult};
use crate::generator::{self, COLUMNS};
use crate::report::Review;
use crate::store::Store;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

pub const MAX_UPLOAD_MB: usize = 50;
pub const SIGNALS: [(&str, &str, &str); 4] = [
    ("emerging", "detect_emerging", "Emerging"),
    ("untapped", "detect_untapped", "Untapped"),
    ("seasonal", "detect_seasonal", "Seasonal"),
    ("blue_ocean", "rank_blue_ocean", "Blue-ocean"),
];

#[derive(Debug, thiserror::Error)]
pub enum StateError {
    #[error("{0}")]
    Permission(String),
    #[error("{0}")]
    Schema(String),
    #[error("{0}")]
    NotFound(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DatasetEntry {
    pub version: String,
    pub name: String,
    pub file: String,
    pub source: String,
    pub builtin: bool,
    pub sha256: String,
    pub parent: Option<String>,
    pub imported_at: String,
    pub imported_by: String,
    pub qa: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Registry {
    pub active: Option<String>,
    pub datasets: Vec<DatasetEntry>,
}

pub struct Screening {
    pub results: BTreeMap<String, ToolResult>,
}

impl Screening {
    pub fn get(&self, key: &str) -> &ToolResult {
        &self.results[key]
    }

    pub fn coverage(&self) -> &Evidence {
        &self.results["coverage"].evidence[0]
    }

    pub fn evidence_by_id(&self, id: &str) -> Option<&Evidence> {
        self.results.values().find_map(|r| r.by_id(id))
    }
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
}

pub fn qa_value(qa: &QaReport) -> Value {
    let excluded: Map<String, Value> = qa.excluded.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
    json!({
        "dataset_version": qa.dataset_version, "total_rows": qa.total_rows, "eligible_rows": qa.eligible_rows,
        "excluded": excluded, "first_month": qa.first_month, "last_month": qa.last_month,
        "n_months": qa.n_months, "regions": qa.regions, "categories": qa.categories,
        "eligible_invoices": qa.eligible_invoices, "credit_lines": qa.credit_lines,
    })
}

pub struct AppData {
    pub readonly: bool,
    pub state_dir: PathBuf,
    pub datasets_dir: PathBuf,
    pub runs_dir: PathBuf,
    pub samples_dir: PathBuf,
    lock: Mutex<()>,
    stores: Mutex<Vec<(String, Arc<Store>)>>,
    screenings: Mutex<HashMap<String, Arc<Screening>>>,
    runs: Mutex<Vec<Arc<RunResult>>>,
}

fn builtin_entry() -> &'static DatasetEntry {
    static B: OnceLock<DatasetEntry> = OnceLock::new();
    B.get_or_init(|| {
        let path = default_dataset();
        let version = std::fs::read(&path).map(|b| file_version(&b)).unwrap_or_else(|_| "ds-missing".into());
        let sha256 = std::fs::read_to_string(root().join("data").join("dataset_manifest.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|m| m.get("sha256").and_then(|s| s.as_str()).map(String::from))
            .unwrap_or_default();
        DatasetEntry {
            version,
            name: "Bundled synthetic dataset (seed 42)".into(),
            file: path.display().to_string(),
            source: "generator".into(),
            builtin: true,
            sha256,
            imported_by: "system".into(),
            ..Default::default()
        }
    })
}

impl AppData {
    pub fn new() -> Self {
        let readonly = std::env::var("VATOPP_READONLY").as_deref() == Ok("1") || on_vercel();
        let state_dir = std::env::var("VATOPP_STATE_DIR").map(PathBuf::from).unwrap_or_else(|_| {
            if on_vercel() {
                std::env::temp_dir().join("vatopp")
            } else {
                root()
            }
        });
        AppData {
            readonly,
            datasets_dir: state_dir.join("data").join("datasets"),
            runs_dir: state_dir.join("runs"),
            samples_dir: root().join("data").join("samples"),
            state_dir,
            lock: Mutex::new(()),
            stores: Mutex::new(vec![]),
            screenings: Mutex::new(HashMap::new()),
            runs: Mutex::new(vec![]),
        }
    }

    pub fn audit(&self, actor: &str, action: &str, detail: Value) {
        if self.readonly {
            return;
        }
        let mut entry = Map::new();
        entry.insert("at".into(), json!(now()));
        entry.insert("actor".into(), json!(actor));
        entry.insert("action".into(), json!(action));
        if let Value::Object(d) = detail {
            entry.extend(d);
        }
        if std::fs::create_dir_all(&self.runs_dir).is_ok() {
            use std::io::Write;
            if let Ok(mut f) =
                std::fs::OpenOptions::new().create(true).append(true).open(self.runs_dir.join("audit.jsonl"))
            {
                let _ = writeln!(f, "{}", Value::Object(entry));
            }
        }
    }

    pub fn audit_tail(&self, n: usize) -> Vec<Value> {
        let Ok(text) = std::fs::read_to_string(self.runs_dir.join("audit.jsonl")) else { return vec![] };
        let lines: Vec<&str> = text.trim().lines().collect();
        lines.iter().rev().take(n).filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    fn registry_path(&self) -> PathBuf {
        self.datasets_dir.join("registry.json")
    }

    pub fn load_registry(&self) -> Registry {
        let mut reg = Registry::default();
        if !self.readonly {
            if let Some(r) = std::fs::read_to_string(self.registry_path()).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                reg = r;
            }
        }
        let builtin = builtin_entry();
        if !reg.datasets.iter().any(|d| d.version == builtin.version) {
            reg.datasets.insert(0, builtin.clone());
        }
        let active_ok = reg.active.as_ref().is_some_and(|a| reg.datasets.iter().any(|d| &d.version == a));
        if !active_ok {
            reg.active = Some(builtin.version.clone());
        }
        reg
    }

    fn save_registry(&self, reg: &Registry) -> Result<()> {
        std::fs::create_dir_all(&self.datasets_dir)?;
        std::fs::write(self.registry_path(), serde_json::to_string_pretty(reg)?)?;
        Ok(())
    }

    pub fn dataset_entry(&self, version: &str) -> Option<DatasetEntry> {
        self.load_registry().datasets.into_iter().find(|d| d.version == version)
    }

    pub fn active_version(&self) -> String {
        self.load_registry().active.unwrap_or_default()
    }

    pub fn get_store(&self, version: Option<&str>) -> Result<Arc<Store>, StateError> {
        let version = version.map(String::from).unwrap_or_else(|| self.active_version());
        {
            let mut stores = self.stores.lock().unwrap();
            if let Some(pos) = stores.iter().position(|(v, _)| *v == version) {
                let item = stores.remove(pos);
                let store = item.1.clone();
                stores.push(item);
                return Ok(store);
            }
        }
        let entry = self.dataset_entry(&version).ok_or_else(|| StateError::NotFound(format!("Unknown dataset {version}")))?;
        let store = Arc::new(Store::from_csv(Path::new(&entry.file)).map_err(|e| StateError::Other(anyhow!("{e}")))?);
        let mut stores = self.stores.lock().unwrap();
        stores.retain(|(v, _)| *v != version);
        stores.push((version, store.clone()));
        while stores.len() > 3 {
            stores.remove(0);
        }
        Ok(store)
    }

    pub fn active_store(&self) -> Result<Arc<Store>, StateError> {
        self.get_store(None)
    }

    pub fn screening(&self, store: &Store) -> Arc<Screening> {
        if let Some(s) = self.screenings.lock().unwrap().get(&store.dataset_version) {
            return s.clone();
        }
        let none: [String; 0] = [];
        let mut results = BTreeMap::new();
        results.insert("emerging".to_string(), emerging::detect_emerging(store, &none, &none, None));
        results.insert("untapped".to_string(), untapped::detect_untapped(store, &none, &none, None));
        results.insert("seasonal".to_string(), seasonal::detect_seasonal(store, &none, &none, None));
        results.insert("blue_ocean".to_string(), blue_ocean::rank_blue_ocean(store, &none, &none, None));
        results.insert("coverage".to_string(), coverage::get_coverage(store, &none, &none));
        let s = Arc::new(Screening { results });
        self.screenings.lock().unwrap().insert(store.dataset_version.clone(), s.clone());
        s
    }

    fn register(&self, path: &Path, name: &str, source: &str, actor: &str, parent: Option<String>) -> Result<DatasetEntry, StateError> {
        let (_, qa) = match load_csv(path) {
            Ok(v) => v,
            Err(e) => {
                let _ = std::fs::remove_file(path);
                return Err(StateError::Schema(e.to_string()));
            }
        };
        if qa.eligible_rows == 0 {
            let _ = std::fs::remove_file(path);
            return Err(StateError::Schema("No row passed the data-quality rules; nothing to import.".into()));
        }
        let version = qa.dataset_version.clone();
        let target = self.datasets_dir.join(format!("{version}.csv"));
        if target != path {
            std::fs::rename(path, &target).context("cannot stage dataset file")?;
        }
        let entry = DatasetEntry {
            version: version.clone(),
            name: name.into(),
            file: target.display().to_string(),
            source: source.into(),
            builtin: false,
            sha256: generator::sha256_file(&target).unwrap_or_default(),
            parent,
            imported_at: now(),
            imported_by: actor.into(),
            qa: Some(qa_value(&qa)),
        };
        {
            let _guard = self.lock.lock().unwrap();
            let mut reg = self.load_registry();
            reg.datasets.retain(|d| d.version != version);
            reg.datasets.push(entry.clone());
            self.save_registry(&reg)?;
        }
        self.audit(actor, "dataset.staged", json!({"version": version, "name": name, "source": source,
                                                   "rows": qa.total_rows, "eligible": qa.eligible_rows}));
        Ok(entry)
    }

    fn read_columns(bytes: &[u8]) -> Result<Vec<Vec<String>>, StateError> {
        let mut rdr = csv::ReaderBuilder::new().flexible(false).from_reader(bytes);
        let headers = rdr.headers().map_err(|e| StateError::Schema(format!("Could not parse CSV: {e}")))?.clone();
        let missing: Vec<&str> = COLUMNS.iter().copied().filter(|c| !headers.iter().any(|h| h.trim() == *c)).collect();
        if !missing.is_empty() {
            return Err(StateError::Schema(format!("Missing required columns: {}", missing.join(", "))));
        }
        let idx: Vec<usize> = COLUMNS.iter().map(|c| headers.iter().position(|h| h.trim() == *c).unwrap()).collect();
        let mut out = Vec::new();
        for rec in rdr.records() {
            let rec = rec.map_err(|e| StateError::Schema(format!("Could not parse CSV: {e}")))?;
            out.push(idx.iter().map(|&i| rec.get(i).unwrap_or("").to_string()).collect());
        }
        Ok(out)
    }

    fn write_rows(path: &Path, rows: &[Vec<String>]) -> Result<()> {
        let mut w = csv::WriterBuilder::new().terminator(csv::Terminator::Any(b'\n')).from_path(path)?;
        w.write_record(COLUMNS)?;
        for r in rows {
            w.write_record(r)?;
        }
        w.flush()?;
        Ok(())
    }

    pub fn import_csv(&self, content: &[u8], filename: &str, mode: &str, actor: &str) -> Result<DatasetEntry, StateError> {
        if self.readonly {
            return Err(StateError::Permission("This deployment is read-only.".into()));
        }
        if !filename.to_lowercase().ends_with(".csv") {
            return Err(StateError::Schema("Only .csv files are accepted.".into()));
        }
        if content.len() > MAX_UPLOAD_MB * 1024 * 1024 {
            return Err(StateError::Schema(format!("File is larger than {MAX_UPLOAD_MB} MB.")));
        }
        let mut rows = Self::read_columns(content)?;
        std::fs::create_dir_all(&self.datasets_dir).context("cannot create dataset folder")?;
        let tmp = self.datasets_dir.join(format!("_upload_{}_{}.csv", std::process::id(), chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)));
        let base_name = Path::new(filename).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "upload.csv".into());
        let (name, parent) = if mode == "append" {
            let parent = self.active_version();
            let entry = self.dataset_entry(&parent).ok_or_else(|| StateError::NotFound(parent.clone()))?;
            let base = std::fs::read(&entry.file).context("cannot read active dataset")?;
            let mut all = Self::read_columns(&base)?;
            all.append(&mut rows);
            rows = all;
            (format!("{} + {base_name}", entry.name), Some(parent))
        } else {
            (base_name, None)
        };
        Self::write_rows(&tmp, &rows)?;
        self.register(&tmp, &name, if mode == "append" { "upload-append" } else { "upload" }, actor, parent)
    }

    pub fn generate_dataset(&self, seed: u64, actor: &str) -> Result<DatasetEntry, StateError> {
        if self.readonly {
            return Err(StateError::Permission("This deployment is read-only.".into()));
        }
        let spec = generator::load_scenarios(&root().join("data").join("scenarios.yaml"))?;
        let (mut rows, _) = generator::generate(&spec, seed)?;
        for r in rows.iter_mut() {
            r.0[0] = r.0[0].replacen("INV-", &format!("INV-G{seed}-"), 1);
        }
        std::fs::create_dir_all(&self.datasets_dir).context("cannot create dataset folder")?;
        let tmp = self.datasets_dir.join(format!("_gen_{seed}.csv"));
        generator::write_csv(&tmp, &rows)?;
        self.register(&tmp, &format!("Generated synthetic dataset (seed {seed})"), "generator", actor, None)
    }

    pub fn activate(&self, version: &str, actor: &str) -> Result<(), StateError> {
        if self.readonly {
            return Err(StateError::Permission("This deployment is read-only.".into()));
        }
        let previous;
        {
            let _guard = self.lock.lock().unwrap();
            let mut reg = self.load_registry();
            if !reg.datasets.iter().any(|d| d.version == version) {
                return Err(StateError::NotFound("Unknown dataset version.".into()));
            }
            previous = reg.active.replace(version.to_string());
            self.save_registry(&reg)?;
        }
        self.screenings.lock().unwrap().clear();
        self.audit(actor, "dataset.activated", json!({"version": version, "previous": previous}));
        Ok(())
    }

    pub fn delete_dataset(&self, version: &str, actor: &str) -> Result<(), StateError> {
        if self.readonly {
            return Err(StateError::Permission("This deployment is read-only.".into()));
        }
        {
            let _guard = self.lock.lock().unwrap();
            let mut reg = self.load_registry();
            let entry = reg.datasets.iter().find(|d| d.version == version).cloned();
            let Some(entry) = entry.filter(|e| !e.builtin) else {
                return Err(StateError::Permission("The bundled dataset cannot be deleted.".into()));
            };
            if reg.active.as_deref() == Some(version) {
                return Err(StateError::Permission("Activate another dataset before deleting this one.".into()));
            }
            reg.datasets.retain(|d| d.version != version);
            self.save_registry(&reg)?;
            let _ = std::fs::remove_file(&entry.file);
            self.stores.lock().unwrap().retain(|(v, _)| v != version);
        }
        self.audit(actor, "dataset.deleted", json!({"version": version}));
        Ok(())
    }

    pub fn save_run(&self, run: RunResult) -> Arc<RunResult> {
        let run = Arc::new(run);
        let mut runs = self.runs.lock().unwrap();
        runs.retain(|r| r.run_id != run.run_id);
        runs.push(run.clone());
        while runs.len() > 50 {
            runs.remove(0);
        }
        run
    }

    pub fn get_run(&self, run_id: &str) -> Option<Arc<RunResult>> {
        if let Some(r) = self.runs.lock().unwrap().iter().find(|r| r.run_id == run_id) {
            return Some(r.clone());
        }
        if !run_id.starts_with("RUN-") || run_id.contains(['/', '\\', '.']) {
            return None;
        }
        let text = std::fs::read_to_string(self.runs_dir.join(format!("{run_id}.json"))).ok()?;
        let run: RunResult = serde_json::from_str(&text).ok()?;
        Some(self.save_run(run))
    }

    pub fn list_runs(&self, limit: usize) -> Vec<Value> {
        let mut items: BTreeMap<String, Value> = BTreeMap::new();
        for r in self.runs.lock().unwrap().iter() {
            items.insert(r.run_id.clone(), json!({"run_id": r.run_id, "question": r.question, "created_at": r.created_at,
                "outcome": r.outcome, "findings": r.findings.len(), "dataset_version": r.dataset_version}));
        }
        if let Ok(dir) = std::fs::read_dir(&self.runs_dir) {
            let mut files: Vec<PathBuf> = dir
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("RUN-")) && p.extension().is_some_and(|e| e == "json"))
                .collect();
            files.sort();
            files.reverse();
            for p in files.into_iter().take(limit) {
                let stem = p.file_stem().unwrap().to_string_lossy().to_string();
                if items.contains_key(&stem) {
                    continue;
                }
                let Some(d) = std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
                items.insert(stem, json!({"run_id": d["run_id"], "question": d["question"], "created_at": d["created_at"],
                    "outcome": d["outcome"], "findings": d["findings"].as_array().map(|a| a.len()).unwrap_or(0),
                    "dataset_version": d.get("dataset_version").cloned().unwrap_or(json!(""))}));
            }
        }
        let reviews = self.load_reviews();
        items
            .into_values()
            .rev()
            .take(limit)
            .map(|mut it| {
                let id = it["run_id"].as_str().unwrap_or("").to_string();
                let status = reviews.get(&id).map(|r| r.status.clone()).unwrap_or_else(|| "Draft".into());
                it["review"] = json!(status);
                it
            })
            .collect()
    }

    pub fn load_reviews(&self) -> BTreeMap<String, Review> {
        std::fs::read_to_string(self.runs_dir.join("reviews.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn set_review(&self, run_id: &str, status: &str, opinion: &str, actor: &str) -> Result<Review, StateError> {
        if self.readonly {
            return Err(StateError::Permission("This deployment is read-only.".into()));
        }
        if !["Draft", "Submitted", "Approved", "Rejected"].contains(&status) {
            return Err(StateError::Schema("Unknown review status.".into()));
        }
        let review = Review {
            status: status.into(),
            opinion: opinion.trim().chars().take(2000).collect(),
            reviewer: actor.into(),
            updated_at: now(),
        };
        {
            let _guard = self.lock.lock().unwrap();
            let mut reviews = self.load_reviews();
            reviews.insert(run_id.into(), review.clone());
            std::fs::create_dir_all(&self.runs_dir).context("cannot create runs folder")?;
            std::fs::write(self.runs_dir.join("reviews.json"), serde_json::to_string_pretty(&reviews).map_err(|e| anyhow!(e))?)
                .context("cannot save review")?;
        }
        self.audit(actor, "brief.review", json!({"run_id": run_id, "status": status}));
        Ok(review)
    }

    pub fn samples(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.samples_dir)
            .map(|d| {
                d.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .filter(|n| n.ends_with(".csv"))
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }
}

impl Default for AppData {
    fn default() -> Self {
        Self::new()
    }
}
