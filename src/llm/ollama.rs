use super::hardware::{probe, recommend, HardwareProfile, RuntimeRecommendation};
use super::{extract_json, llm_disabled, LlmBackend, LlmError, LlmUsage};
use crate::config::root;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SEED: u64 = 42;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub backend: String,
    pub host: String,
    pub model: String,
    pub device: String,
    pub num_ctx: u32,
    pub max_output_tokens: u32,
    pub planner_max_tokens: u32,
    pub keep_alive: String,
    pub timeout_seconds: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        LlmConfig {
            backend: "ollama".into(),
            host: "http://127.0.0.1:11434".into(),
            model: "qwen2.5:1.5b".into(),
            device: "auto".into(),
            num_ctx: 4096,
            max_output_tokens: 600,
            planner_max_tokens: 512,
            keep_alive: "30m".into(),
            timeout_seconds: 60,
        }
    }
}

impl LlmConfig {
    pub fn load() -> Self {
        let mut cfg: LlmConfig = std::fs::read_to_string(root().join("config").join("llm.yaml"))
            .ok()
            .and_then(|t| serde_yaml::from_str(&t).ok())
            .unwrap_or_default();
        if let Ok(m) = std::env::var("VATOPP_LLM_MODEL") {
            cfg.model = m;
        }
        if let Ok(h) = std::env::var("VATOPP_OLLAMA_HOST") {
            cfg.host = h;
        }
        if let Ok(d) = std::env::var("VATOPP_LLM_DEVICE") {
            cfg.device = d;
        }
        if let Some(t) = std::env::var("VATOPP_OLLAMA_TIMEOUT").ok().and_then(|s| s.parse().ok()) {
            cfg.timeout_seconds = t;
        }
        cfg.host = cfg.host.trim_end_matches('/').to_string();
        cfg
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct LoadedModel {
    pub size_gb: f64,
    pub vram_gb: f64,
    pub gpu_share_pct: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LlmStatus {
    pub server_up: bool,
    pub host: String,
    pub model: String,
    pub version: String,
    pub model_installed: bool,
    pub loaded: Option<LoadedModel>,
    pub recommendation: RuntimeRecommendation,
    pub hardware: HardwareProfile,
    pub disabled: bool,
}

pub struct OllamaClient {
    pub cfg: LlmConfig,
    pub recommendation: RuntimeRecommendation,
    agent: ureq::Agent,
    usage: LlmUsage,
    checked: Mutex<Option<(Instant, bool)>>,
}

fn make_agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build();
    ureq::Agent::new_with_config(config)
}

fn get_json(agent: &ureq::Agent, url: &str) -> Option<Value> {
    let mut resp = agent.get(url).call().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.body_mut().read_json().ok()
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

impl OllamaClient {
    pub fn new(cfg: LlmConfig) -> Self {
        let recommendation = recommend(probe(), &cfg.model, &cfg.device, cfg.num_ctx);
        let agent = make_agent(Duration::from_secs(cfg.timeout_seconds.max(5)));
        OllamaClient { cfg, recommendation, agent, usage: LlmUsage::default(), checked: Mutex::new(None) }
    }

    fn quick(&self) -> ureq::Agent {
        make_agent(Duration::from_millis(1500))
    }

    pub fn installed_models(&self) -> Vec<String> {
        get_json(&self.quick(), &format!("{}/api/tags", self.cfg.host))
            .and_then(|t| t.get("models").and_then(|m| m.as_array()).cloned())
            .map(|a| a.iter().filter_map(|m| m.get("name").and_then(|n| n.as_str()).map(String::from)).collect())
            .unwrap_or_default()
    }

    fn has_model(&self, names: &[String]) -> bool {
        names.iter().any(|n| *n == self.cfg.model || *n == format!("{}:latest", self.cfg.model))
    }

    pub fn available(&self) -> bool {
        if llm_disabled() {
            return false;
        }
        let mut guard = self.checked.lock().unwrap();
        if let Some((at, ok)) = *guard {
            if at.elapsed() < Duration::from_secs(30) {
                return ok;
            }
        }
        let ok = self.has_model(&self.installed_models());
        *guard = Some((Instant::now(), ok));
        ok
    }

    pub fn loaded(&self) -> Option<LoadedModel> {
        let ps = get_json(&self.quick(), &format!("{}/api/ps", self.cfg.host))?;
        let m = ps
            .get("models")?
            .as_array()?
            .iter()
            .find(|m| m.get("name").and_then(|n| n.as_str()).is_some_and(|n| n.starts_with(&self.cfg.model)))?;
        let size = m.get("size").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let vram = m.get("size_vram").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let gb = 1024f64.powi(3);
        Some(LoadedModel {
            size_gb: round2(size / gb),
            vram_gb: round2(vram / gb),
            gpu_share_pct: if size > 0.0 { (100.0 * vram / size).round() as u32 } else { 0 },
        })
    }

    pub fn status(&self) -> LlmStatus {
        let names = self.installed_models();
        let version = get_json(&self.quick(), &format!("{}/api/version", self.cfg.host))
            .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(String::from));
        LlmStatus {
            server_up: !names.is_empty() || version.is_some(),
            host: self.cfg.host.clone(),
            model: self.cfg.model.clone(),
            version: version.unwrap_or_default(),
            model_installed: self.has_model(&names),
            loaded: self.loaded(),
            recommendation: self.recommendation.clone(),
            hardware: probe().clone(),
            disabled: llm_disabled(),
        }
    }

    pub fn options(&self, num_predict: u32) -> Value {
        let rec = &self.recommendation;
        let mut opts = json!({
            "temperature": 0, "seed": SEED, "num_ctx": rec.num_ctx, "num_thread": rec.num_thread,
            "num_batch": rec.num_batch, "num_predict": num_predict
        });
        if rec.device == "cpu" {
            opts["num_gpu"] = json!(0);
        }
        opts
    }

    pub fn warmup(&self) -> Result<(), LlmError> {
        let body = json!({"model": self.cfg.model, "keep_alive": self.cfg.keep_alive,
                          "options": self.options(self.cfg.max_output_tokens)});
        let resp = self.agent.post(&format!("{}/api/generate", self.cfg.host)).send_json(&body);
        match resp {
            Ok(r) if r.status().is_success() => Ok(()),
            Ok(r) => Err(LlmError::Unavailable(format!("cannot load {}: HTTP {}", self.cfg.model, r.status()))),
            Err(e) => Err(LlmError::Unavailable(format!("cannot load {}: {e}", self.cfg.model))),
        }
    }

    pub fn request_body(&self, system: &str, user: &str, schema: &Value, max_tokens: u32) -> Value {
        json!({
            "model": self.cfg.model,
            "stream": false,
            "format": schema,
            "keep_alive": self.cfg.keep_alive,
            "options": self.options(max_tokens),
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user}
            ]
        })
    }

    pub fn device_label(&self) -> String {
        match self.loaded() {
            Some(l) if l.gpu_share_pct > 0 => format!("GPU {}%", l.gpu_share_pct),
            Some(_) => "CPU".into(),
            None => self.recommendation.device.to_uppercase(),
        }
    }

    pub fn reset_usage(&mut self) {
        self.usage = LlmUsage::default();
    }
}

pub fn parse_chat_response(payload: &Value) -> Result<Value, LlmError> {
    if let Some(err) = payload.get("error").and_then(|e| e.as_str()) {
        return Err(LlmError::Unavailable(format!("Ollama error: {err}")));
    }
    if payload.get("done_reason").and_then(|r| r.as_str()) == Some("length") {
        return Err(LlmError::BadOutput("output truncated at num_predict".into()));
    }
    let text = payload
        .pointer("/message/content")
        .and_then(|c| c.as_str())
        .ok_or_else(|| LlmError::BadOutput("no message content in response".into()))?;
    let out = extract_json(text)?;
    if !out.is_object() {
        return Err(LlmError::BadOutput("expected a JSON object".into()));
    }
    Ok(out)
}

impl LlmBackend for OllamaClient {
    fn model_id(&self) -> String {
        self.cfg.model.clone()
    }

    fn device(&self) -> String {
        self.device_label()
    }

    fn structured(&mut self, system: &str, user: &str, schema: &Value, max_tokens: u32) -> Result<Value, LlmError> {
        if !self.available() {
            return Err(LlmError::Unavailable(format!(
                "Ollama at {} is not reachable or model {} is not pulled",
                self.cfg.host, self.cfg.model
            )));
        }
        let body = self.request_body(system, user, schema, max_tokens);
        let url = format!("{}/api/chat", self.cfg.host);
        let t0 = Instant::now();
        let result = self.agent.post(&url).send_json(&body);
        self.usage.latency_ms += t0.elapsed().as_secs_f64() * 1000.0;
        let mut resp = result.map_err(|e| LlmError::Unavailable(format!("Ollama request failed: {e}")))?;
        let status = resp.status().as_u16();
        let payload: Value = resp.body_mut().read_json().unwrap_or(Value::Null);
        if !(200..300).contains(&status) {
            let msg = payload.get("error").and_then(|e| e.as_str()).unwrap_or("");
            return Err(LlmError::Unavailable(format!("Ollama HTTP {status}: {}", &msg[..msg.len().min(200)])));
        }
        let eval_count = payload.get("eval_count").and_then(|v| v.as_u64()).unwrap_or(0);
        self.usage.calls += 1;
        self.usage.input_tokens += payload.get("prompt_eval_count").and_then(|v| v.as_u64()).unwrap_or(0);
        self.usage.output_tokens += eval_count;
        self.usage.load_ms += payload.get("load_duration").and_then(|v| v.as_f64()).unwrap_or(0.0) / 1e6;
        if let Some(d) = payload.get("eval_duration").and_then(|v| v.as_f64()).filter(|d| *d > 0.0) {
            self.usage.tokens_per_second.push((eval_count as f64 / (d / 1e9) * 10.0).round() / 10.0);
        }
        self.usage.models.push(payload.get("model").and_then(|m| m.as_str()).unwrap_or(&self.cfg.model).to_string());
        parse_chat_response(&payload)
    }

    fn usage(&self) -> LlmUsage {
        self.usage.clone()
    }
}
