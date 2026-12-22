use crate::models::ProcessRow;
use sysinfo::{ProcessesToUpdate, System};

const PROTECTED: &[&str] = &[
    "idle",
    "system",
    "registry",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "svchost",
    "dwm",
    "explorer",
    "fontdrvhost",
    "memcompression",
    "sihost",
    "ctfmon",
    "audiodg",
    "spoolsv",
    "securityhealthservice",
    "msmpeng",
    "nissrv",
    "conhost",
    "runtimebroker",
    "startmenuexperiencehost",
    "optimizadorpc",
];

pub fn list_top_processes(sys: &mut System, limit: usize) -> Vec<ProcessRow> {
    sys.refresh_processes(ProcessesToUpdate::All);
    let my_pid = std::process::id();
    let mut rows: Vec<ProcessRow> = sys
        .processes()
        .iter()
        .filter_map(|(pid, proc_)| {
            let pid_u32 = pid.as_u32();
            if pid_u32 == my_pid {
                return None;
            }
            let raw_name = proc_.name().to_string_lossy().to_string();
            let base = raw_name.strip_suffix(".exe").unwrap_or(&raw_name);
            if PROTECTED.iter().any(|p| p.eq_ignore_ascii_case(base)) {
                return None;
            }
            Some(ProcessRow {
                name: base.to_string(),
                pid: pid_u32,
                ram_mb: proc_.memory() / (1024 * 1024),
                priority: "—".to_string(),
            })
        })
        .collect();
    rows.sort_by(|a, b| b.ram_mb.cmp(&a.ram_mb));
    rows.truncate(limit);
    rows
}

pub fn find_running_games(sys: &mut System, game_exes: &[String]) -> Vec<(u32, String)> {
    if game_exes.is_empty() {
        return Vec::new();
    }
    sys.refresh_processes(ProcessesToUpdate::All);
    let targets: Vec<String> = game_exes
        .iter()
        .map(|g| {
            let s = g.trim().to_lowercase();
            s.strip_suffix(".exe").unwrap_or(&s).to_string()
        })
        .collect();
    let mut found = Vec::new();
    for (pid, p) in sys.processes() {
        let name = p.name().to_string_lossy().to_string();
        let base = name.strip_suffix(".exe").unwrap_or(&name).to_lowercase();
        if targets.iter().any(|t| t == &base) {
            found.push((pid.as_u32(), name));
        }
    }
    found
}
