use serde::{Deserialize, Serialize};

pub const APP_VERSION: &str = "v5.0 Rust";
pub const TASK_NAME: &str = "OptimizadorPC";
pub const OWN_PLAN_GUID: &str = "3c1d6a7e-5b2f-4f0e-9a51-0c0ffee0aa01";
pub const ULTIMATE_GUID: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
pub const HIGH_PERF_GUID: &str = "8c5e7fda-e8bf-4a96-9a85-e6e09a20f6e2";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Settings {
    #[serde(default)]
    pub games: Vec<String>,
    #[serde(default = "default_true")]
    pub auto_priority: bool,
    #[serde(default = "default_true")]
    pub auto_turbo: bool,
    #[serde(default = "default_true")]
    pub notify: bool,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub tray_hint_shown: bool,
    #[serde(default = "default_true")]
    pub widget: bool,
    #[serde(default)]
    pub widget_x: Option<f32>,
    #[serde(default)]
    pub widget_y: Option<f32>,
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            games: Vec::new(),
            auto_priority: true,
            auto_turbo: true,
            notify: true,
            close_to_tray: true,
            tray_hint_shown: false,
            widget: true,
            widget_x: None,
            widget_y: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RegistryBackupEntry {
    pub path: String,
    pub name: String,
    #[serde(rename = "Type")]
    pub value_type: String,
    pub old: serde_json::Value,
    pub existed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Backup {
    #[serde(default)]
    pub registry: Vec<RegistryBackupEntry>,
    #[serde(default)]
    pub power_scheme: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct GpuInfo {
    pub name: String,
    pub driver: String,
    pub vram_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct HwFacts {
    pub gpus: Vec<GpuInfo>,
    pub no_gpu_driver: bool,
    pub gpu_name: String,
    pub integrated_only: bool,
    pub hags_supported: bool,
    pub ram_gb: f64,
    pub cpu_name: String,
    pub cpu_desc: String,
    pub single_channel: bool,
    pub xmp_off: bool,
    pub sys_hdd: bool,
    pub recommendations: Vec<String>,
    pub report: String,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetrySnapshot {
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub gpu_pct: Option<f32>,
    pub gpu_mem_bytes: u64,
    pub temp_c: Option<f32>,
    pub temp_source: String,
    pub disk_pct: f32,
    pub disk_free_bytes: u64,
    pub disk_total_bytes: u64,
    pub disks_summary: String,
    pub net_down_bps: f64,
    pub net_up_bps: f64,
}

#[derive(Debug, Clone)]
pub struct ProcessRow {
    pub name: String,
    pub pid: u32,
    pub ram_mb: u64,
    pub priority: String,
}

#[derive(Debug, Clone)]
pub struct StartupItem {
    pub name: String,
    pub command: String,
    pub location: String,
    pub approved_key: String,
    pub is_hkcu: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Panel,
    Sistema,
    Optimizar,
    Procesos,
    Arranque,
    Juegos,
    Audio,
    Ajustes,
}

pub fn format_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
}

pub fn format_rate(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
    }
}
