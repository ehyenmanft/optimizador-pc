use crate::models::StartupItem;
use std::fs;
use std::path::PathBuf;
use winreg::enums::*;
use winreg::RegKey;

struct RunSource {
    is_hkcu: bool,
    run_path: &'static str,
    approved_path: &'static str,
    loc: &'static str,
}

const RUN_SOURCES: &[RunSource] = &[
    RunSource {
        is_hkcu: true,
        run_path: r"Software\Microsoft\Windows\CurrentVersion\Run",
        approved_path: r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
        loc: "Registro (usuario)",
    },
    RunSource {
        is_hkcu: false,
        run_path: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
        approved_path: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run",
        loc: "Registro (equipo)",
    },
    RunSource {
        is_hkcu: false,
        run_path: r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
        approved_path: r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run32",
        loc: "Registro (equipo, 32 bits)",
    },
];

fn hive(is_hkcu: bool) -> RegKey {
    if is_hkcu {
        RegKey::predef(HKEY_CURRENT_USER)
    } else {
        RegKey::predef(HKEY_LOCAL_MACHINE)
    }
}

fn is_approved_enabled(is_hkcu: bool, approved_path: &str, name: &str) -> bool {
    let Ok(key) = hive(is_hkcu).open_subkey(approved_path) else {
        return true;
    };
    let Ok(val) = key.get_raw_value(name) else {
        return true;
    };
    if let Some(&first) = val.bytes.first() {
        (first & 1) == 0
    } else {
        true
    }
}

pub fn get_startup_items() -> Vec<StartupItem> {
    let mut items = Vec::new();

    for src in RUN_SOURCES {
        if let Ok(key) = hive(src.is_hkcu).open_subkey(src.run_path) {
            for (name, val) in key.enum_values().flatten() {
                if name.is_empty() {
                    continue;
                }
                let enabled = is_approved_enabled(src.is_hkcu, src.approved_path, &name);
                let cmd = key.get_value::<String, _>(&name).unwrap_or_else(|_| {
                    String::from_utf8_lossy(&val.bytes).to_string()
                });
                items.push(StartupItem {
                    name,
                    command: cmd,
                    location: src.loc.to_string(),
                    approved_key: src.approved_path.to_string(),
                    is_hkcu: src.is_hkcu,
                    enabled,
                });
            }
        }
    }

    let mut folders: Vec<(PathBuf, bool, &'static str, &'static str)> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        folders.push((
            PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
            true,
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            "Carpeta Inicio (usuario)",
        ));
    }
    if let Ok(pd) = std::env::var("PROGRAMDATA") {
        folders.push((
            PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs\Startup"),
            false,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\StartupFolder",
            "Carpeta Inicio (todos)",
        ));
    }

    for (folder, is_hkcu, approved, loc) in folders {
        if let Ok(rd) = fs::read_dir(&folder) {
            for entry in rd.flatten() {
                let p = entry.path();
                if !p.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if name.eq_ignore_ascii_case("desktop.ini") {
                    continue;
                }
                let enabled = is_approved_enabled(is_hkcu, approved, &name);
                items.push(StartupItem {
                    name,
                    command: p.to_string_lossy().to_string(),
                    location: loc.to_string(),
                    approved_key: approved.to_string(),
                    is_hkcu,
                    enabled,
                });
            }
        }
    }

    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

pub fn set_startup_enabled(item: &StartupItem, enable: bool) -> Result<(), String> {
    let (key, _) = hive(item.is_hkcu)
        .create_subkey(&item.approved_key)
        .map_err(|e| e.to_string())?;
    let mut bytes = [0u8; 12];
    bytes[0] = if enable { 2 } else { 3 };
    if !enable {
        let now_unix = chrono::Utc::now().timestamp() as u64;
        let filetime = (now_unix + 11_644_473_600) * 10_000_000;
        bytes[4..12].copy_from_slice(&filetime.to_le_bytes());
    }
    let val = winreg::RegValue {
        vtype: REG_BINARY,
        bytes: bytes.to_vec(),
    };
    key.set_raw_value(&item.name, &val)
        .map_err(|e| e.to_string())
}
