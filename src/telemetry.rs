use crate::models::TelemetrySnapshot;
use crate::win32;
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks};
use wmi::{COMLibrary, WMIConnection};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct GpuMemRow {
    dedicated_usage: Option<u64>,
    shared_usage: Option<u64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct GpuEngRow {
    utilization_percentage: Option<u64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct SensorRow {
    name: Option<String>,
    value: Option<f64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct AcpiThermalRow {
    current_temperature: Option<u64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct PerfThermalRow {
    temperature: Option<u64>,
}

pub struct TelemetryWorker {
    running: Arc<AtomicBool>,
    pub snapshot: Arc<Mutex<TelemetrySnapshot>>,
}

impl TelemetryWorker {
    pub fn start() -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let snapshot = Arc::new(Mutex::new(TelemetrySnapshot::default()));
        let r_clone = Arc::clone(&running);
        let s_clone = Arc::clone(&snapshot);

        // Fast 1s loop: CPU, RAM, Network, Disks
        let r_fast = Arc::clone(&running);
        let s_fast = Arc::clone(&snapshot);
        thread::spawn(move || {
            let sys_drive = std::env::var("SystemDrive")
                .unwrap_or_else(|_| "C:".to_string())
                .to_uppercase();
            let mut disks = Disks::new_with_refreshed_list();
            let mut networks = Networks::new_with_refreshed_list();
            let mut last_net = Instant::now();
            let mut tick: u64 = 0;

            // Prime CPU delta
            let _ = win32::cpu_usage_pct();

            while r_fast.load(Ordering::Relaxed) {
                let cpu = win32::cpu_usage_pct();
                let ram = win32::ram_stats();
                let ram_used = ram.total_bytes.saturating_sub(ram.avail_bytes);

                // Network delta (skip virtual/loopback where possible)
                networks.refresh();
                let elapsed = last_net.elapsed().as_secs_f64().max(0.1);
                last_net = Instant::now();
                let mut rx_delta = 0u64;
                let mut tx_delta = 0u64;
                for (name, data) in &networks {
                    let l = name.to_lowercase();
                    if l.contains("loopback")
                        || l.contains("cloudflare")
                        || l.contains("warp")
                        || l.contains("vethernet")
                        || l.contains("tap-")
                    {
                        continue;
                    }
                    rx_delta = rx_delta.saturating_add(data.received());
                    tx_delta = tx_delta.saturating_add(data.transmitted());
                }
                let down_bps = rx_delta as f64 / elapsed;
                let up_bps = tx_delta as f64 / elapsed;

                // Disks every 3 ticks
                let mut disk_update = None;
                if tick % 3 == 0 {
                    disks.refresh();
                    let mut lines = Vec::new();
                    let mut sys_free = 0u64;
                    let mut sys_total = 0u64;
                    let mut sys_pct = 0.0f32;
                    for d in &disks {
                        let mount = d.mount_point().to_string_lossy().trim_end_matches('\\').to_uppercase();
                        let tot = d.total_space();
                        let free = d.available_space();
                        if tot == 0 {
                            continue;
                        }
                        let pct = (((tot.saturating_sub(free)) as f64 / tot as f64) * 100.0) as f32;
                        lines.push(format!(
                            "{mount}  {pct:.0}% usado ({:.1} GB libres)",
                            free as f64 / (1024.0 * 1024.0 * 1024.0)
                        ));
                        if mount == sys_drive {
                            sys_free = free;
                            sys_total = tot;
                            sys_pct = pct;
                        }
                    }
                    disk_update = Some((sys_pct, sys_free, sys_total, lines.join("\n")));
                }

                if let Ok(mut snap) = s_fast.lock() {
                    snap.cpu_pct = cpu;
                    snap.ram_pct = ram.load_pct;
                    snap.ram_used_bytes = ram_used;
                    snap.ram_total_bytes = ram.total_bytes;
                    snap.net_down_bps = down_bps;
                    snap.net_up_bps = up_bps;
                    if let Some((pct, free, tot, summary)) = disk_update {
                        snap.disk_pct = pct;
                        snap.disk_free_bytes = free;
                        snap.disk_total_bytes = tot;
                        snap.disks_summary = summary;
                    }
                }

                tick = tick.wrapping_add(1);
                for _ in 0..10 {
                    if !r_fast.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });

        // Slow 2.5s WMI background loop: GPU usage/mem + Temperature
        thread::spawn(move || {
            let Ok(com) = COMLibrary::new() else { return };
            let wmi_cim = WMIConnection::new(com).ok();
            let wmi_lhm = WMIConnection::with_namespace_path(r"root\LibreHardwareMonitor", com).ok();
            let wmi_ohm = WMIConnection::with_namespace_path(r"root\OpenHardwareMonitor", com).ok();
            let wmi_acpi = WMIConnection::with_namespace_path(r"root\wmi", com).ok();
            let mut tick: u64 = 0;

            while r_clone.load(Ordering::Relaxed) {
                let mut gpu_pct: Option<f32> = None;
                let mut gpu_mem: u64 = 0;

                if let Some(ref wmi) = wmi_cim {
                    if let Ok(mems) = wmi.raw_query::<GpuMemRow>(
                        "SELECT DedicatedUsage, SharedUsage FROM Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory",
                    ) {
                        gpu_mem = mems
                            .iter()
                            .map(|m| m.dedicated_usage.unwrap_or(0).saturating_add(m.shared_usage.unwrap_or(0)))
                            .max()
                            .unwrap_or(0);
                    }
                    if let Ok(engs) = wmi.raw_query::<GpuEngRow>(
                        "SELECT UtilizationPercentage FROM Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine WHERE Name LIKE '%engtype_3D'",
                    ) {
                        if !engs.is_empty() {
                            let sum: u64 = engs.iter().filter_map(|e| e.utilization_percentage).sum();
                            gpu_pct = Some((sum as f32).min(100.0));
                        }
                    }
                }

                let mut temp_update: Option<(Option<f32>, String)> = None;
                if tick % 2 == 0 {
                    let mut temp_c: Option<f32> = None;
                    let mut temp_src = String::new();

                    for opt_wmi in [&wmi_lhm, &wmi_ohm] {
                        if temp_c.is_some() {
                            break;
                        }
                        if let Some(w) = opt_wmi {
                            if let Ok(sensors) = w.raw_query::<SensorRow>(
                                "SELECT Name, Value FROM Sensor WHERE SensorType='Temperature'",
                            ) {
                                if let Some(best) = sensors
                                    .into_iter()
                                    .filter_map(|s| {
                                        let v = s.value?;
                                        if v > 5.0 && v < 125.0 {
                                            Some((v as f32, s.name.unwrap_or_default()))
                                        } else {
                                            None
                                        }
                                    })
                                    .max_by(|a, b| a.0.total_cmp(&b.0))
                                {
                                    temp_c = Some(best.0.round());
                                    temp_src = best.1;
                                }
                            }
                        }
                    }

                    if temp_c.is_none() {
                        if let Some(ref w) = wmi_acpi {
                            if let Ok(rows) = w.raw_query::<AcpiThermalRow>(
                                "SELECT CurrentTemperature FROM MSAcpi_ThermalZoneTemperature",
                            ) {
                                if let Some(r) = rows.first() {
                                    let raw = r.current_temperature.unwrap_or(0);
                                    if raw > 2732 {
                                        let c = (raw as f64 - 2732.0) / 10.0;
                                        if c > 5.0 && c < 125.0 {
                                            temp_c = Some(c.round() as f32);
                                            temp_src = "ACPI".to_string();
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if temp_c.is_none() {
                        if let Some(ref w) = wmi_cim {
                            if let Ok(rows) = w.raw_query::<PerfThermalRow>(
                                "SELECT Temperature FROM Win32_PerfFormattedData_Counters_ThermalZoneInformation",
                            ) {
                                if let Some(r) = rows.into_iter().find(|r| r.temperature.unwrap_or(0) > 273) {
                                    let c = r.temperature.unwrap_or(0) as f64 - 273.15;
                                    if c > 5.0 && c < 125.0 {
                                        temp_c = Some(c.round() as f32);
                                        temp_src = "Sistema".to_string();
                                    }
                                }
                            }
                        }
                    }

                    temp_update = Some((temp_c, temp_src));
                }

                if let Ok(mut snap) = s_clone.lock() {
                    snap.gpu_pct = gpu_pct;
                    snap.gpu_mem_bytes = gpu_mem;
                    if let Some((tc, ts)) = temp_update {
                        snap.temp_c = tc;
                        snap.temp_source = ts;
                    }
                }

                tick = tick.wrapping_add(1);
                for _ in 0..25 {
                    if !r_clone.load(Ordering::Relaxed) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
            }
        });

        Self { running, snapshot }
    }

    pub fn stop(&self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

impl Drop for TelemetryWorker {
    fn drop(&mut self) {
        self.stop();
    }
}
