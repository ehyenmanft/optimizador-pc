use crate::models::{format_gb, GpuInfo, HwFacts};
use crate::tweaks;
use serde::Deserialize;
use std::collections::HashSet;
use winreg::enums::*;
use winreg::RegKey;
use wmi::{COMLibrary, WMIConnection};

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32Os {
    caption: Option<String>,
    build_number: Option<String>,
    total_visible_memory_size: Option<u64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32Cpu {
    name: Option<String>,
    number_of_cores: Option<u32>,
    number_of_logical_processors: Option<u32>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32Video {
    name: Option<String>,
    driver_version: Option<String>,
    adapter_r_a_m: Option<u64>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32Mem {
    capacity: Option<u64>,
    #[serde(rename = "SMBIOSMemoryType")]
    smbios_memory_type: Option<u32>,
    speed: Option<u32>,
    configured_clock_speed: Option<u32>,
    manufacturer: Option<String>,
    part_number: Option<String>,
    bank_label: Option<String>,
    device_locator: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32MemArray {
    memory_devices: Option<u32>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct MsftPhysicalDisk {
    friendly_name: Option<String>,
    media_type: Option<u16>,
    bus_type: Option<u16>,
    size: Option<u64>,
    device_id: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32SoundDriver {
    device_name: Option<String>,
    manufacturer: Option<String>,
    driver_version: Option<String>,
    driver_date: Option<String>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct Win32SoundDevice {
    name: Option<String>,
    status: Option<String>,
}

fn mem_type_name(code: u32) -> &'static str {
    match code {
        20 => "DDR",
        21 => "DDR2",
        24 => "DDR3",
        26 => "DDR4",
        34 => "DDR5",
        35 => "LPDDR5",
        _ => "DDR?",
    }
}

fn media_type_name(code: u16) -> &'static str {
    match code {
        3 => "HDD",
        4 => "SSD",
        5 => "SCM",
        _ => "Desconocido",
    }
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct MsftPartition {
    disk_number: Option<u32>,
    drive_letter: Option<char>,
}

fn find_system_disk_number(storage_wmi: &WMIConnection) -> Option<u32> {
    let sys_letter = std::env::var("SystemDrive")
        .ok()
        .and_then(|s| s.chars().next())
        .map(|c| c.to_ascii_uppercase())?;
    let parts: Vec<MsftPartition> = storage_wmi
        .raw_query("SELECT DiskNumber, DriveLetter FROM MSFT_Partition")
        .unwrap_or_default();
    parts
        .into_iter()
        .find(|p| p.drive_letter.map(|c| c.to_ascii_uppercase()) == Some(sys_letter))
        .and_then(|p| p.disk_number)
}

fn bus_type_name(code: u16) -> &'static str {
    match code {
        1 => "SCSI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        11 => "SATA",
        17 => "NVMe",
        _ => "Otro",
    }
}

fn vram_from_registry(gpu_name: &str) -> Option<u64> {
    let class_key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}")
        .ok()?;
    for sub in class_key.enum_keys().flatten() {
        if sub.len() != 4 || !sub.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(k) = class_key.open_subkey(&sub) else { continue };
        let desc: String = k.get_value("DriverDesc").unwrap_or_default();
        if !desc.eq_ignore_ascii_case(gpu_name) {
            continue;
        }
        if let Ok(q) = k.get_value::<u64, _>("HardwareInformation.qwMemorySize") {
            if q > 0 {
                return Some(q);
            }
        }
        if let Ok(raw) = k.get_raw_value("HardwareInformation.MemorySize") {
            if raw.bytes.len() == 4 {
                let d = u32::from_le_bytes([raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3]]) as u64;
                if d > 0 {
                    return Some(d);
                }
            } else if raw.bytes.len() == 8 {
                let q = u64::from_le_bytes([
                    raw.bytes[0], raw.bytes[1], raw.bytes[2], raw.bytes[3],
                    raw.bytes[4], raw.bytes[5], raw.bytes[6], raw.bytes[7],
                ]);
                if q > 0 {
                    return Some(q);
                }
            }
        }
    }
    None
}

fn is_virtual_gpu(name: &str) -> bool {
    let l = name.to_lowercase();
    l.contains("basic display")
        || l.contains("básico")
        || l.contains("remote")
        || l.contains("virtual")
        || l.contains("parsec")
}

fn is_integrated_gpu(name: &str) -> bool {
    let l = name.to_lowercase();
    (l.contains("intel") && (l.contains("hd") || l.contains("uhd") || l.contains("iris") || l.contains("intel(r) graphics")))
        || (l.contains("radeon(tm)") && (l.contains("vega") || l.contains("graphics")))
        || l == "amd radeon(tm) graphics"
}

fn detect_channel(label: &str) -> Option<String> {
    let l = label.to_lowercase();
    let ctrl = if let Some(idx) = l.find("controller") {
        let rest = l[idx + 10..].trim_start();
        rest.chars().next().filter(|c| c.is_ascii_digit()).map(|c| format!("C{c}")).unwrap_or_default()
    } else {
        String::new()
    };
    for token in ["channel", "ch", "dimm", "ddr4", "ddr5", "ddr3", "ddr"] {
        if let Some(pos) = l.find(token) {
            let after = l[pos + token.len()..].trim_start_matches(|c: char| c == ' ' || c == '_' || c == '-');
            if let Some(ch) = after.chars().next() {
                if matches!(ch, 'a' | 'b' | 'c' | 'd') {
                    return Some(format!("{ctrl}{}", ch.to_ascii_uppercase()));
                }
            }
        }
    }
    None
}

pub fn analyze_hardware() -> HwFacts {
    let mut hw = HwFacts::default();
    let Ok(com) = COMLibrary::new() else {
        hw.report = "No se pudo inicializar COM/WMI.".to_string();
        return hw;
    };
    let Ok(wmi) = WMIConnection::new(com) else {
        hw.report = "No se pudo conectar a WMI.".to_string();
        return hw;
    };

    // OS
    let os_list: Vec<Win32Os> = wmi.raw_query("SELECT Caption, BuildNumber, TotalVisibleMemorySize FROM Win32_OperatingSystem").unwrap_or_default();
    let os = os_list.first();
    let os_caption = os.and_then(|o| o.caption.clone()).unwrap_or_else(|| "Windows".to_string());
    let os_build = os.and_then(|o| o.build_number.clone()).unwrap_or_default();
    let total_ram_bytes = os.and_then(|o| o.total_visible_memory_size).unwrap_or(0) * 1024;
    hw.ram_gb = (total_ram_bytes as f64 / (1024.0 * 1024.0 * 1024.0) * 10.0).round() / 10.0;

    // CPU
    let cpus: Vec<Win32Cpu> = wmi.raw_query("SELECT Name, NumberOfCores, NumberOfLogicalProcessors FROM Win32_Processor").unwrap_or_default();
    let raw_cpu_name = cpus.first().and_then(|c| c.name.clone()).unwrap_or_else(|| "CPU".to_string()).trim().to_string();
    let cores = cpus.first().and_then(|c| c.number_of_cores).unwrap_or(0);
    let threads = cpus.first().and_then(|c| c.number_of_logical_processors).unwrap_or(0);
    hw.cpu_name = raw_cpu_name
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("CPU", "")
        .split('@')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    hw.cpu_desc = format!("{cores} núcleos / {threads} hilos");

    // GPU
    let videos: Vec<Win32Video> = wmi.raw_query("SELECT Name, DriverVersion, AdapterRAM FROM Win32_VideoController").unwrap_or_default();
    for v in videos {
        let name = v.name.unwrap_or_else(|| "GPU".to_string());
        let driver = v.driver_version.unwrap_or_default();
        let vram = vram_from_registry(&name).unwrap_or_else(|| v.adapter_r_a_m.unwrap_or(0));
        hw.gpus.push(GpuInfo {
            name,
            driver,
            vram_bytes: vram,
        });
    }
    let real_gpus: Vec<&GpuInfo> = hw.gpus.iter().filter(|g| !is_virtual_gpu(&g.name)).collect();
    hw.no_gpu_driver = real_gpus.is_empty();
    if let Some(first) = real_gpus.first() {
        hw.gpu_name = first.name.clone();
    } else {
        hw.gpu_name = "sin driver".to_string();
    }
    let dedicated: Vec<&&GpuInfo> = real_gpus.iter().filter(|g| !is_integrated_gpu(&g.name)).collect();
    hw.integrated_only = !real_gpus.is_empty() && dedicated.is_empty();
    if let Some(d) = dedicated.first() {
        hw.gpu_name = d.name.clone();
    }
    hw.hags_supported = real_gpus.iter().any(|g| {
        g.driver
            .split('.')
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
            >= 27
    });

    // RAM / Dual Channel
    let mods: Vec<Win32Mem> = wmi.raw_query("SELECT Capacity, SMBIOSMemoryType, Speed, ConfiguredClockSpeed, Manufacturer, PartNumber, BankLabel, DeviceLocator FROM Win32_PhysicalMemory").unwrap_or_default();
    let arrs: Vec<Win32MemArray> = wmi.raw_query("SELECT MemoryDevices FROM Win32_PhysicalMemoryArray").unwrap_or_default();
    let total_slots: u32 = arrs.iter().filter_map(|a| a.memory_devices).sum();

    hw.single_channel = mods.len() == 1 && total_slots > 1;
    hw.xmp_off = mods.iter().any(|m| {
        let cfg = m.configured_clock_speed.unwrap_or(0);
        let spd = m.speed.unwrap_or(0);
        cfg > 0 && cfg < spd
    });

    // Disks (Storage WMI namespace)
    let mut disk_lines = Vec::new();
    if let Ok(storage_wmi) = WMIConnection::with_namespace_path(r"root\Microsoft\Windows\Storage", com) {
        let sys_disk_num = find_system_disk_number(&storage_wmi);
        let disks: Vec<MsftPhysicalDisk> = storage_wmi
            .raw_query("SELECT FriendlyName, MediaType, BusType, Size, DeviceId FROM MSFT_PhysicalDisk")
            .unwrap_or_default();
        for d in &disks {
            let fname = d.friendly_name.clone().unwrap_or_else(|| "Disco".to_string());
            let mtype = d.media_type.unwrap_or(0);
            let btype = d.bus_type.unwrap_or(0);
            let size = d.size.unwrap_or(0);
            let dev_num = d.device_id.as_deref().and_then(|s| s.parse::<u32>().ok());
            let is_sys = match (sys_disk_num, dev_num) {
                (Some(sn), Some(dn)) => sn == dn,
                _ => dev_num == Some(0),
            };
            if mtype == 3 && is_sys {
                hw.sys_hdd = true;
            }
            disk_lines.push(format!(
                "DISCO:   {}  -  {} / {}  -  {}",
                fname,
                media_type_name(mtype),
                bus_type_name(btype),
                format_gb(size)
            ));
        }
    }

    // Build report
    let mut lines = Vec::new();
    lines.push(format!("SISTEMA: {os_caption} (build {os_build})"));
    lines.push(format!("CPU:     {raw_cpu_name}  -  {cores} núcleos / {threads} hilos"));
    lines.push(format!("RAM:     {} utilizables", format_gb(total_ram_bytes)));
    for g in &hw.gpus {
        lines.push(format!(
            "GPU:     {}  -  VRAM dedicada: {}  -  driver {}",
            g.name,
            format_gb(g.vram_bytes),
            g.driver
        ));
    }
    lines.extend(disk_lines);

    let hags_val = tweaks::get_reg_dword(r"HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode");
    let hags_text = if !hw.hags_supported {
        "no compatible con esta GPU/driver"
    } else if hags_val == Some(2) {
        "activada"
    } else {
        "desactivada"
    };
    lines.push(format!("Programación de GPU acelerada por hardware: {hags_text}"));
    lines.push(format!("Plan de energía: {}", tweaks::get_active_scheme_line()));
    lines.push(String::new());
    lines.push("=== RAM / DUAL CHANNEL ===".to_string());

    let describe = |m: &Win32Mem| {
        format!(
            "{} {} a {} MT/s ({} {})",
            format_gb(m.capacity.unwrap_or(0)),
            mem_type_name(m.smbios_memory_type.unwrap_or(0)),
            m.speed.unwrap_or(0),
            m.manufacturer.clone().unwrap_or_default().trim(),
            m.part_number.clone().unwrap_or_default().trim()
        )
    };

    if mods.is_empty() {
        lines.push("No se pudieron leer los módulos de RAM.".to_string());
    } else if mods.len() == 1 {
        lines.push("Estado: SINGLE CHANNEL (un solo módulo).".to_string());
        lines.push("  Pierdes cerca de la mitad del ancho de banda de memoria. Con gráficos integrados".to_string());
        lines.push("  el impacto en juegos puede ser de 20-50% de FPS.".to_string());
        if total_slots > 1 {
            lines.push(format!(
                "  Tienes {} ranura(s) libre(s). Solución: añadir un módulo IDÉNTICO al actual:",
                total_slots - 1
            ));
            lines.push(format!("  -> {}", describe(&mods[0])));
        } else {
            lines.push("  Windows reporta una sola ranura: no se puede pasar a dual channel.".to_string());
        }
    } else {
        let channels: Vec<String> = mods
            .iter()
            .filter_map(|m| {
                let s = format!(
                    "{} {}",
                    m.bank_label.clone().unwrap_or_default(),
                    m.device_locator.clone().unwrap_or_default()
                );
                detect_channel(&s)
            })
            .collect();
        let distinct: HashSet<&String> = channels.iter().collect();
        if total_slots >= 2 && mods.len() as u32 == total_slots && mods.len() % 2 == 0 {
            lines.push(format!(
                "Estado: DUAL CHANNEL. Todas las ranuras ({total_slots}) están ocupadas."
            ));
        } else if channels.len() == mods.len() && distinct.len() >= 2 {
            lines.push(format!(
                "Estado: DUAL CHANNEL (probable). Canales: {}",
                channels.join(", ")
            ));
        } else if channels.len() == mods.len() && distinct.len() == 1 {
            lines.push(format!(
                "Estado: los {} módulos parecen estar en el MISMO canal ({}).",
                mods.len(),
                channels[0]
            ));
        } else {
            lines.push(format!(
                "Estado: {} módulos instalados; no se pudo deducir el canal.",
                mods.len()
            ));
        }
        let caps: HashSet<u64> = mods.iter().filter_map(|m| m.capacity).collect();
        if caps.len() > 1 {
            lines.push("  Aviso: módulos de distinta capacidad -> modo flex/asimétrico.".to_string());
        }
        let speeds: HashSet<u32> = mods.iter().filter_map(|m| m.speed).collect();
        if speeds.len() > 1 {
            lines.push("  Aviso: velocidades distintas -> funcionan a la del más lento.".to_string());
        }
    }
    if hw.xmp_off {
        if let Some(m) = mods.iter().find(|m| {
            let c = m.configured_clock_speed.unwrap_or(0);
            c > 0 && c < m.speed.unwrap_or(0)
        }) {
            lines.push(format!(
                "  La RAM funciona a {} MT/s pero admite {} MT/s. Activa XMP/EXPO en la BIOS.",
                m.configured_clock_speed.unwrap_or(0),
                m.speed.unwrap_or(0)
            ));
        }
    }
    lines.push("  Para confirmar: CPU-Z -> pestaña \"Memory\" -> campo \"Channel #\".".to_string());
    lines.push(String::new());
    lines.push("Módulos detectados:".to_string());
    for m in &mods {
        lines.push(format!(
            "  [{} / {}]  {}",
            m.bank_label.clone().unwrap_or_default().trim(),
            m.device_locator.clone().unwrap_or_default().trim(),
            describe(m)
        ));
    }
    lines.push(format!("  Ranuras totales reportadas: {total_slots}"));
    hw.report = lines.join("\n");

    // Recommendations
    let mut rec = Vec::new();
    if hw.no_gpu_driver {
        rec.push("• No hay driver de gráficos instalado. Instálalo desde Sistema > \"Drivers de la GPU\".".to_string());
    } else if hw.integrated_only {
        rec.push(format!("• Tu gráfica es integrada ({}). Una GPU dedicada multiplica el rendimiento en juegos.", hw.gpu_name));
    }
    if hw.sys_hdd {
        rec.push("• Windows está en un disco mecánico (HDD). Un SSD SATA es la mejora más notable.".to_string());
        rec.push("• Optimiza el disco C: desde Sistema y desactiva programas en \"Arranque\".".to_string());
    }
    if hw.ram_gb < 8.0 {
        rec.push(format!("• Tienes {:.1} GB de RAM. Para juegos actuales conviene tener 16 GB.", hw.ram_gb));
    }
    if hw.single_channel {
        rec.push("• La RAM está en single channel. Añadir un módulo idéntico activa el dual channel.".to_string());
    }
    if hw.xmp_off {
        rec.push("• La RAM funciona por debajo de su velocidad. Activa XMP/EXPO en la BIOS.".to_string());
    }
    if rec.is_empty() {
        rec.push("• Tu equipo está bien equilibrado. Usa el Modo Turbo al jugar.".to_string());
    }
    rec.push("• Añade tus juegos en \"Mis juegos\" para que el Modo Turbo se active solo.".to_string());
    hw.recommendations = rec;

    hw
}

pub fn get_audio_report() -> String {
    let mut lines = vec!["=== HARDWARE DE AUDIO ===".to_string()];
    if let Ok(com) = COMLibrary::new() {
        if let Ok(wmi) = WMIConnection::new(com) {
            let drivers: Vec<Win32SoundDriver> = wmi
                .raw_query("SELECT DeviceName, Manufacturer, DriverVersion, DriverDate FROM Win32_PnPSignedDriver WHERE DeviceClass='MEDIA'")
                .unwrap_or_default();
            for d in drivers {
                let date = d.driver_date.unwrap_or_default();
                let short_date = if date.len() >= 8 {
                    format!("{}-{}-{}", &date[0..4], &date[4..6], &date[6..8])
                } else {
                    date
                };
                lines.push(format!(
                    "  {}  -  {}  -  driver {} ({})",
                    d.device_name.unwrap_or_default(),
                    d.manufacturer.unwrap_or_default(),
                    d.driver_version.unwrap_or_default(),
                    short_date
                ));
            }
            lines.push(String::new());
            lines.push("=== SALIDAS / ENTRADAS DE AUDIO ===".to_string());
            let devs: Vec<Win32SoundDevice> = wmi
                .raw_query("SELECT Name, Status FROM Win32_SoundDevice")
                .unwrap_or_default();
            if devs.is_empty() {
                lines.push("  No se detectaron dispositivos.".to_string());
            } else {
                for d in devs {
                    let st = if d.status.as_deref() == Some("OK") {
                        "activo"
                    } else {
                        "desconectado/deshabilitado"
                    };
                    lines.push(format!("  {}  -  {}", d.name.unwrap_or_default(), st));
                }
            }
        }
    }
    lines.push(String::new());
    lines.push("=== PARA MÁS VOLUMEN ===".to_string());
    lines.push("  1. \"Panel de sonido\" -> doble clic en tu altavoz -> pestaña \"Mejoras\" ->".to_string());
    lines.push("     marca \"Ecualización de sonoridad\". Sube el volumen percibido sin distorsionar.".to_string());
    lines.push("  2. Equalizer APO + Peace (gratis): amplifica por encima del 100% y ecualiza.".to_string());
    lines.push("  3. Revisa el volumen por aplicación: un juego o navegador pueden estar bajos.".to_string());
    lines.push("  4. Altavoces externos: perilla física al máximo y Windows al 80-100%.".to_string());
    lines.join("\n")
}
