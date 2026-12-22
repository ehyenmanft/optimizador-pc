use crate::models::{Backup, Settings};
use std::fs;
use std::path::{Path, PathBuf};

pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn settings_path() -> PathBuf {
    app_dir().join("optimizador_ajustes.json")
}

pub fn backup_path() -> PathBuf {
    app_dir().join("optimizador_respaldo.json")
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("OptimizadorPC.exe"))
}

fn read_json_strip_bom(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    Some(raw.trim_start_matches('\u{feff}').to_string())
}

pub fn load_settings() -> Settings {
    let p = settings_path();
    if let Some(txt) = read_json_strip_bom(&p) {
        if let Ok(mut s) = serde_json::from_str::<Settings>(&txt) {
            s.games.retain(|g| !g.trim().is_empty());
            return s;
        }
    }
    Settings::default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    fs::write(settings_path(), json).map_err(|e| e.to_string())
}

pub fn load_backup() -> Backup {
    let p = backup_path();
    if let Some(txt) = read_json_strip_bom(&p) {
        if let Ok(b) = serde_json::from_str::<Backup>(&txt) {
            return b;
        }
    }
    Backup::default()
}

pub fn save_backup(b: &Backup) -> Result<(), String> {
    let json = serde_json::to_string_pretty(b).map_err(|e| e.to_string())?;
    fs::write(backup_path(), json).map_err(|e| e.to_string())
}

pub fn remove_backup() {
    let _ = fs::remove_file(backup_path());
}
