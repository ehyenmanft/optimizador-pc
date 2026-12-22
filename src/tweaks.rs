use crate::config;
use crate::models::{Backup, RegistryBackupEntry, HIGH_PERF_GUID, OWN_PLAN_GUID, ULTIMATE_GUID};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use winreg::enums::*;
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn run_hidden(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    if out.status.success() {
        Ok(stdout)
    } else {
        Err(if stderr.trim().is_empty() { stdout } else { stderr })
    }
}

/// Splits PowerShell-style registry path (`HKLM:\...` or `HKCU:\...`) into `(hive, subkey)`.
pub fn parse_reg_path(ps_path: &str) -> Option<(winreg::HKEY, String)> {
    let p = ps_path.trim();
    if let Some(rest) = p.strip_prefix("HKLM:\\").or_else(|| p.strip_prefix("HKLM\\")) {
        Some((HKEY_LOCAL_MACHINE, rest.to_string()))
    } else if let Some(rest) = p.strip_prefix("HKCU:\\").or_else(|| p.strip_prefix("HKCU\\")) {
        Some((HKEY_CURRENT_USER, rest.to_string()))
    } else {
        None
    }
}

pub fn get_reg_dword(ps_path: &str, name: &str) -> Option<u32> {
    let (hive, sub) = parse_reg_path(ps_path)?;
    let key = RegKey::predef(hive).open_subkey(&sub).ok()?;
    key.get_value::<u32, _>(name).ok()
}

fn get_reg_value_json(ps_path: &str, name: &str, val_type: &str) -> Option<serde_json::Value> {
    let (hive, sub) = parse_reg_path(ps_path)?;
    let key = RegKey::predef(hive).open_subkey(&sub).ok()?;
    match val_type {
        "String" => key.get_value::<String, _>(name).ok().map(serde_json::Value::String),
        _ => key.get_value::<u32, _>(name).ok().map(|v| serde_json::Value::from(v)),
    }
}

fn set_reg_value_json(
    ps_path: &str,
    name: &str,
    val: &serde_json::Value,
    val_type: &str,
) -> Result<(), String> {
    let (hive, sub) = parse_reg_path(ps_path).ok_or_else(|| format!("Ruta inválida: {ps_path}"))?;
    let (key, _) = RegKey::predef(hive)
        .create_subkey(&sub)
        .map_err(|e| format!("{ps_path}: {e}"))?;
    match val_type {
        "String" => {
            let s = val.as_str().unwrap_or("");
            key.set_value(name, &s).map_err(|e| e.to_string())
        }
        _ => {
            let n = val.as_u64().unwrap_or(0) as u32;
            key.set_value(name, &n).map_err(|e| e.to_string())
        }
    }
}

fn delete_reg_value(ps_path: &str, name: &str) {
    if let Some((hive, sub)) = parse_reg_path(ps_path) {
        if let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(&sub, KEY_SET_VALUE) {
            let _ = key.delete_value(name);
        }
    }
}

pub fn set_reg_tracked(
    backup: &mut Backup,
    ps_path: &str,
    name: &str,
    val: serde_json::Value,
    val_type: &str,
) -> Result<(), String> {
    let already = backup
        .registry
        .iter()
        .any(|e| e.path.eq_ignore_ascii_case(ps_path) && e.name.eq_ignore_ascii_case(name));
    if !already {
        let old = get_reg_value_json(ps_path, name, val_type);
        backup.registry.push(RegistryBackupEntry {
            path: ps_path.to_string(),
            name: name.to_string(),
            value_type: val_type.to_string(),
            existed: old.is_some(),
            old: old.unwrap_or(serde_json::Value::Null),
        });
    }
    set_reg_value_json(ps_path, name, &val, val_type)
}

// --- Power plans ---

pub fn get_active_scheme_line() -> String {
    match run_hidden("powercfg", &["/getactivescheme"]) {
        Ok(s) => s
            .split_once(':')
            .map(|(_, r)| r.trim().to_string())
            .unwrap_or_else(|| s.trim().to_string()),
        Err(_) => "desconocido".to_string(),
    }
}

pub fn get_active_scheme_guid() -> Option<String> {
    let out = run_hidden("powercfg", &["/getactivescheme"]).ok()?;
    extract_guid(&out)
}

fn extract_guid(text: &str) -> Option<String> {
    for tok in text.split_whitespace() {
        let t = tok.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
        if t.len() == 36
            && t.chars().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == '-'
                } else {
                    c.is_ascii_hexdigit()
                }
            })
        {
            return Some(t.to_lowercase());
        }
    }
    None
}

pub fn set_power_scheme(guid: &str) -> Result<(), String> {
    run_hidden("powercfg", &["/setactive", guid]).map(|_| ())
}

pub fn enable_performance_plan() -> String {
    let list = run_hidden("powercfg", &["/list"]).unwrap_or_default();
    if !list.to_lowercase().contains(OWN_PLAN_GUID) {
        let _ = run_hidden("powercfg", &["/duplicatescheme", ULTIMATE_GUID, OWN_PLAN_GUID]);
    }
    if set_power_scheme(OWN_PLAN_GUID).is_ok() {
        return "Plan \"Máximo rendimiento\" activado.".to_string();
    }
    if set_power_scheme(HIGH_PERF_GUID).is_ok() {
        return "Plan \"Alto rendimiento\" activado.".to_string();
    }
    "Este equipo no permite planes de alto rendimiento (Modern Standby). Usa el deslizador de Windows.".to_string()
}

// --- Optimization actions ---

pub struct OptDef {
    pub id: &'static str,
    pub title: &'static str,
    pub desc: &'static str,
    pub requires_hags: bool,
}

pub const OPT_DEFS: &[OptDef] = &[
    OptDef {
        id: "power",
        title: "Plan de energía de máximo rendimiento",
        desc: "La CPU no baja su frecuencia. En portátiles, úsalo enchufado: gasta más batería.",
        requires_hags: false,
    },
    OptDef {
        id: "hags",
        title: "Programación de GPU acelerada por hardware (HAGS)",
        desc: "Reduce la latencia de la GPU. Requiere reiniciar.",
        requires_hags: true,
    },
    OptDef {
        id: "gamemode",
        title: "Activar Modo juego de Windows",
        desc: "Windows prioriza el juego y pausa actualizaciones mientras juegas.",
        requires_hags: false,
    },
    OptDef {
        id: "gamedvr",
        title: "Desactivar grabación en segundo plano (Xbox Game Bar)",
        desc: "Evita que Windows grabe la pantalla continuamente mientras juegas.",
        requires_hags: false,
    },
    OptDef {
        id: "multimedia",
        title: "Prioridad multimedia para juegos (CPU/GPU/red)",
        desc: "Asigna más tiempo de CPU y GPU a las tareas de juego.",
        requires_hags: false,
    },
    OptDef {
        id: "bgapps",
        title: "Desactivar apps de la Tienda en segundo plano",
        desc: "Las apps como Correo, Fotos o Noticias dejan de ejecutarse cuando no las usas.",
        requires_hags: false,
    },
    OptDef {
        id: "transparency",
        title: "Desactivar transparencias de Windows",
        desc: "Libera un poco de GPU, útil con gráficos integrados.",
        requires_hags: false,
    },
    OptDef {
        id: "pagefile",
        title: "Archivo de paginación administrado por el sistema",
        desc: "Evita cierres por falta de memoria. No aumenta los FPS.",
        requires_hags: false,
    },
    OptDef {
        id: "temp",
        title: "Limpiar archivos temporales",
        desc: "Borra la carpeta temporal del usuario, la de Windows y la caché de Windows Update.",
        requires_hags: false,
    },
];

pub fn apply_optimization(id: &str, backup: &mut Backup) -> Result<String, String> {
    match id {
        "power" => {
            if backup.power_scheme.is_none() {
                backup.power_scheme = get_active_scheme_guid();
            }
            Ok(enable_performance_plan())
        }
        "hags" => {
            set_reg_tracked(
                backup,
                r"HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
                "HwSchMode",
                serde_json::Value::from(2),
                "DWord",
            )?;
            Ok("Programación de GPU acelerada por hardware activada (requiere reiniciar).".to_string())
        }
        "gamemode" => {
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\GameBar",
                "AutoGameModeEnabled",
                serde_json::Value::from(1),
                "DWord",
            )?;
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\GameBar",
                "AllowAutoGameMode",
                serde_json::Value::from(1),
                "DWord",
            )?;
            Ok("Modo juego activado.".to_string())
        }
        "gamedvr" => {
            set_reg_tracked(
                backup,
                r"HKCU:\System\GameConfigStore",
                "GameDVR_Enabled",
                serde_json::Value::from(0),
                "DWord",
            )?;
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\GameDVR",
                "AppCaptureEnabled",
                serde_json::Value::from(0),
                "DWord",
            )?;
            Ok("Grabación en segundo plano de Xbox Game Bar desactivada.".to_string())
        }
        "multimedia" => {
            let sp = r"HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile";
            set_reg_tracked(backup, sp, "SystemResponsiveness", serde_json::Value::from(10), "DWord")?;
            set_reg_tracked(
                backup,
                sp,
                "NetworkThrottlingIndex",
                serde_json::Value::from(0xFFFF_FFFFu32),
                "DWord",
            )?;
            let games = format!(r"{sp}\Tasks\Games");
            set_reg_tracked(backup, &games, "GPU Priority", serde_json::Value::from(8), "DWord")?;
            set_reg_tracked(backup, &games, "Priority", serde_json::Value::from(6), "DWord")?;
            set_reg_tracked(
                backup,
                &games,
                "Scheduling Category",
                serde_json::Value::String("High".to_string()),
                "String",
            )?;
            set_reg_tracked(
                backup,
                &games,
                "SFIO Priority",
                serde_json::Value::String("High".to_string()),
                "String",
            )?;
            Ok("Prioridad de CPU/GPU para juegos aumentada (perfil multimedia).".to_string())
        }
        "bgapps" => {
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\BackgroundAccessApplications",
                "GlobalUserDisabled",
                serde_json::Value::from(1),
                "DWord",
            )?;
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Search",
                "BackgroundAppGlobalToggle",
                serde_json::Value::from(0),
                "DWord",
            )?;
            Ok("Apps de la Tienda en segundo plano desactivadas.".to_string())
        }
        "transparency" => {
            set_reg_tracked(
                backup,
                r"HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "EnableTransparency",
                serde_json::Value::from(0),
                "DWord",
            )?;
            Ok("Efectos de transparencia de Windows desactivados.".to_string())
        }
        "pagefile" => {
            set_auto_pagefile()
        }
        "temp" => {
            Ok(clear_temp_files())
        }
        _ => Err("Optimización desconocida".to_string()),
    }
}

pub fn disable_audio_ducking(backup: &mut Backup) -> Result<String, String> {
    set_reg_tracked(
        backup,
        r"HKCU:\Software\Microsoft\Multimedia\Audio",
        "UserDuckingPreference",
        serde_json::Value::from(3),
        "DWord",
    )?;
    let _ = config::save_backup(backup);
    Ok("Windows ya no bajará el volumen automáticamente durante llamadas.".to_string())
}

pub fn restart_audio_services() -> Result<String, String> {
    let _ = run_hidden("net", &["stop", "Audiosrv", "/y"]);
    let _ = run_hidden("net", &["stop", "AudioEndpointBuilder", "/y"]);
    let _ = run_hidden("net", &["start", "AudioEndpointBuilder"]);
    run_hidden("net", &["start", "Audiosrv"])
        .map(|_| "Servicios de audio reiniciados.".to_string())
}

fn set_auto_pagefile() -> Result<String, String> {
    let pc_name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let wmic_res = if !pc_name.is_empty() {
        let where_clause = format!("name='{pc_name}'");
        run_hidden(
            "wmic",
            &[
                "computersystem",
                "where",
                &where_clause,
                "set",
                "AutomaticManagedPagefile=True",
            ],
        )
    } else {
        Err("COMPUTERNAME no definido".to_string())
    };
    wmic_res
        .map(|_| "Archivo de paginación administrado por Windows (aplica tras reiniciar).".to_string())
        .or_else(|_| {
            // Fallback via PowerShell CIM if wmic is absent on newer Win11 builds
            run_hidden(
                "powershell",
                &[
                    "-NoProfile",
                    "-Command",
                    "$cs = Get-CimInstance Win32_ComputerSystem; if (-not $cs.AutomaticManagedPagefile) { Set-CimInstance -InputObject $cs -Property @{ AutomaticManagedPagefile = $true } }",
                ],
            )
            .map(|_| "Archivo de paginación administrado por Windows (aplica tras reiniciar).".to_string())
        })
}

pub fn undo_optimizations(backup: &mut Backup) -> Result<String, String> {
    for entry in &backup.registry {
        if entry.existed {
            let _ = set_reg_value_json(&entry.path, &entry.name, &entry.old, &entry.value_type);
        } else {
            delete_reg_value(&entry.path, &entry.name);
        }
    }
    if let Some(ref guid) = backup.power_scheme {
        let _ = set_power_scheme(guid);
    }
    config::remove_backup();
    *backup = Backup::default();
    Ok("Ajustes revertidos a los valores originales. Reinicia para que todo surta efecto.".to_string())
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                total = total.saturating_add(dir_size(&p));
            } else if let Ok(m) = e.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

fn remove_dir_contents(path: &Path) {
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                let _ = fs::remove_dir_all(&p);
            } else {
                let _ = fs::remove_file(&p);
            }
        }
    }
}

pub fn clear_temp_files() -> String {
    let mut targets: Vec<PathBuf> = Vec::new();
    if let Ok(t) = std::env::var("TEMP") {
        targets.push(PathBuf::from(t));
    }
    if let Ok(w) = std::env::var("WINDIR") {
        targets.push(Path::new(&w).join("Temp"));
        targets.push(Path::new(&w).join("SoftwareDistribution").join("Download"));
    }
    let mut before = 0u64;
    let mut after = 0u64;
    for p in &targets {
        if !p.exists() {
            continue;
        }
        before = before.saturating_add(dir_size(p));
        remove_dir_contents(p);
        after = after.saturating_add(dir_size(p));
    }
    let freed_mb = before.saturating_sub(after) as f64 / (1024.0 * 1024.0);
    format!("Archivos temporales eliminados: {freed_mb:.0} MB liberados (los en uso se omiten).")
}

pub fn optimize_disk_c() -> String {
    match run_hidden("defrag", &["C:", "/O"]) {
        Ok(_) => "Disco C: optimizado (desfragmentado si es HDD, TRIM si es SSD).".to_string(),
        Err(e) => format!("No se pudo optimizar el disco C: {e}"),
    }
}

pub fn create_restore_point() -> String {
    let res = run_hidden(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            "Enable-ComputerRestore -Drive \"$env:SystemDrive\\\" -ErrorAction SilentlyContinue; Checkpoint-Computer -Description 'Optimizador PC' -RestorePointType MODIFY_SETTINGS -ErrorAction Stop",
        ],
    );
    match res {
        Ok(_) => "Punto de restauración creado.".to_string(),
        Err(e) => format!("No se pudo crear el punto de restauración: {}", e.trim()),
    }
}
