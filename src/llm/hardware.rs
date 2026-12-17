use serde::Serialize;
use std::process::Command;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize)]
pub struct Gpu {
    pub name: String,
    pub total_mb: u64,
    pub free_mb: u64,
    pub memory_total_gb: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HardwareProfile {
    pub cpu_physical: usize,
    pub cpu_logical: usize,
    pub ram_total_gb: f64,
    pub ram_available_gb: f64,
    pub gpus: Vec<Gpu>,
}

impl HardwareProfile {
    pub fn best_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().max_by_key(|g| g.free_mb)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeRecommendation {
    pub device: String,
    pub model: String,
    pub num_thread: usize,
    pub num_ctx: u32,
    pub num_batch: u32,
    pub reason: String,
}

pub fn model_footprint_gb(model: &str) -> f64 {
    match model {
        "qwen2.5:0.5b" => 0.7,
        "qwen2.5:1.5b" => 1.6,
        "qwen2.5:3b" => 2.6,
        "qwen2.5:7b" => 5.4,
        _ => 2.0,
    }
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn nvidia_gpus() -> Vec<Gpu> {
    let Ok(out) = Command::new("nvidia-smi")
        .args(["--query-gpu=name,memory.total,memory.free", "--format=csv,noheader,nounits"])
        .output()
    else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split(',').map(|p| p.trim()).collect();
            match parts.as_slice() {
                [name, total, free] => {
                    let (total, free) = (total.parse::<u64>().ok()?, free.parse::<u64>().ok()?);
                    Some(Gpu {
                        name: name.to_string(),
                        total_mb: total,
                        free_mb: free,
                        memory_total_gb: round1(total as f64 / 1024.0),
                    })
                }
                _ => None,
            }
        })
        .collect()
}

pub fn probe() -> &'static HardwareProfile {
    static P: OnceLock<HardwareProfile> = OnceLock::new();
    P.get_or_init(|| {
        let mut sys = sysinfo::System::new().ok();
        if let Some(s) = sys.as_mut() {
            s.refresh_memory();
        }
        let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let physical = sysinfo::System::physical_core_count().unwrap_or((logical / 2).max(1));
        HardwareProfile {
            cpu_physical: physical,
            cpu_logical: logical,
            ram_total_gb: round1(sys.as_ref().map(|s| s.total_memory()).unwrap_or(0) as f64 / 1024f64.powi(3)),
            ram_available_gb: round1(sys.as_ref().map(|s| s.available_memory()).unwrap_or(0) as f64 / 1024f64.powi(3)),
            gpus: nvidia_gpus(),
        }
    })
}

pub const VRAM_RESERVE_GB: f64 = 0.3;

pub fn recommend(profile: &HardwareProfile, model: &str, device_pref: &str, num_ctx: u32) -> RuntimeRecommendation {
    let need = model_footprint_gb(model);
    let required = ((need + VRAM_RESERVE_GB) * 10.0).round() / 10.0;
    let gpu = profile.best_gpu();
    let free_gb = gpu.map(|g| g.free_mb as f64 / 1024.0).unwrap_or(0.0);
    let threads = profile.cpu_physical.max(1);
    let rec = |device: &str, batch: u32, reason: String| RuntimeRecommendation {
        device: device.into(),
        model: model.into(),
        num_thread: threads,
        num_ctx,
        num_batch: batch,
        reason,
    };
    match gpu {
        None => rec("cpu", 256, format!("No NVIDIA GPU detected: CPU inference with {threads} threads (one per physical core).")),
        Some(_) if device_pref == "cpu" => {
            rec("cpu", 256, format!("CPU forced by configuration: CPU inference with {threads} threads (one per physical core)."))
        }
        Some(g) if free_gb >= required => rec(
            "gpu",
            512,
            format!(
                "{}: {free_gb:.1} GB free VRAM fits the model (~{need:.1} GB + {VRAM_RESERVE_GB:.1} GB reserve): all \
                 layers on GPU.",
                g.name
            ),
        ),
        Some(g) => rec(
            "hybrid",
            512,
            format!(
                "{}: {:.1} GB free VRAM < ~{required:.1} GB needed (model ~{need:.1} GB + {VRAM_RESERVE_GB:.1} GB \
                 reserve): Ollama offloads as many layers as fit and runs the rest on {threads} CPU threads.",
                g.name,
                (free_gb * 10.0).floor() / 10.0
            ),
        ),
    }
}
