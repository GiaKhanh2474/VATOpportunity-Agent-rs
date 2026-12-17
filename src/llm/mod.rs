pub mod hardware;
pub mod ollama;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::path::Path;

#[derive(Debug, Clone, thiserror::Error)]
pub enum LlmError {
    #[error("LLM unavailable: {0}")]
    Unavailable(String),
    #[error("LLM output rejected: {0}")]
    BadOutput(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmUsage {
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub latency_ms: f64,
    pub load_ms: f64,
    pub tokens_per_second: Vec<f64>,
    pub models: Vec<String>,
}

impl LlmUsage {
    pub fn since(&self, before: &LlmUsage) -> LlmUsage {
        LlmUsage {
            calls: self.calls.saturating_sub(before.calls),
            input_tokens: self.input_tokens.saturating_sub(before.input_tokens),
            output_tokens: self.output_tokens.saturating_sub(before.output_tokens),
            latency_ms: self.latency_ms - before.latency_ms,
            load_ms: self.load_ms - before.load_ms,
            tokens_per_second: self.tokens_per_second[before.tokens_per_second.len().min(self.tokens_per_second.len())..].to_vec(),
            models: self.models[before.models.len().min(self.models.len())..].to_vec(),
        }
    }
}

pub trait LlmBackend: Send {
    fn model_id(&self) -> String;
    fn device(&self) -> String;
    fn structured(&mut self, system: &str, user: &str, schema: &Value, max_tokens: u32) -> Result<Value, LlmError>;
    fn usage(&self) -> LlmUsage;
}

pub fn extract_json(text: &str) -> Result<Value, LlmError> {
    if let Ok(v) = serde_json::from_str::<Value>(text.trim()) {
        return Ok(v);
    }
    let start = text.find('{').ok_or_else(|| LlmError::BadOutput("no JSON object in output".into()))?;
    let bytes = text.as_bytes();
    let (mut depth, mut in_str, mut esc) = (0i32, false, false);
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_str {
            match (esc, b) {
                (true, _) => esc = false,
                (false, b'\\') => esc = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return serde_json::from_str(&text[start..=i])
                        .map_err(|e| LlmError::BadOutput(format!("invalid JSON: {e}")));
                }
            }
            _ => {}
        }
    }
    Err(LlmError::BadOutput("unterminated JSON object".into()))
}

pub struct ScriptedLlm {
    pub replies: VecDeque<Result<Value, LlmError>>,
    pub prompts: Vec<(String, String)>,
    usage: LlmUsage,
}

impl ScriptedLlm {
    pub fn new(replies: Vec<Result<Value, LlmError>>) -> Self {
        ScriptedLlm { replies: replies.into(), prompts: vec![], usage: LlmUsage::default() }
    }
}

impl LlmBackend for ScriptedLlm {
    fn model_id(&self) -> String {
        "scripted-test-llm".into()
    }
    fn device(&self) -> String {
        "none".into()
    }
    fn structured(&mut self, system: &str, user: &str, _schema: &Value, _max_tokens: u32) -> Result<Value, LlmError> {
        self.prompts.push((system.to_string(), user.to_string()));
        self.usage.calls += 1;
        self.usage.models.push(self.model_id());
        self.replies.pop_front().unwrap_or_else(|| Err(LlmError::Unavailable("no scripted reply left".into())))
    }
    fn usage(&self) -> LlmUsage {
        self.usage.clone()
    }
}

pub fn load_dotenv(root: &Path) {
    let Ok(text) = std::fs::read_to_string(root.join(".env")) else { return };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim().trim_matches('"').trim_matches('\''));
        if !k.is_empty() && !v.is_empty() && std::env::var_os(k).is_none() {
            std::env::set_var(k, v);
        }
    }
}

pub struct LoadedLlm {
    pub backend: Option<Box<dyn LlmBackend>>,
    pub status: String,
}

pub fn llm_disabled() -> bool {
    std::env::var("VATOPP_DISABLE_LLM").as_deref() == Ok("1") || crate::config::on_vercel()
}

pub fn load_backend() -> LoadedLlm {
    if llm_disabled() {
        return LoadedLlm {
            backend: None,
            status: "LLM disabled (VATOPP_DISABLE_LLM=1): deterministic planner".into(),
        };
    }
    let client = ollama::OllamaClient::new(ollama::LlmConfig::load());
    let status = client.status();
    if !(status.server_up && status.model_installed) {
        let why = if status.server_up { format!("model {} not pulled", status.model) } else { format!("no server at {}", status.host) };
        return LoadedLlm { backend: None, status: format!("Ollama not available ({why}): deterministic planner") };
    }
    let label = format!(
        "Ollama {} · model {} · {} ({})",
        status.version, status.model, status.recommendation.device, status.recommendation.reason
    );
    LoadedLlm { backend: Some(Box::new(client)), status: label }
}
