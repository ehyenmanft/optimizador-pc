use std::sync::Mutex;
use windows::core::{w, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetSystemTimes, OpenEventW, OpenProcess, SetEvent,
    SetPriorityClass, TerminateProcess, WaitForSingleObject, EVENT_MODIFY_STATE,
    HIGH_PRIORITY_CLASS, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[link(name = "ntdll")]
extern "system" {
    fn RtlAdjustPrivilege(
        privilege: u32,
        enable: u8,
        current_thread: u8,
        previous: *mut u8,
    ) -> u32;
    fn NtSetSystemInformation(
        info_class: u32,
        info: *mut i32,
        length: u32,
    ) -> u32;
}

const ERROR_ALREADY_EXISTS: u32 = 183;

pub struct SingleInstance {
    _mutex: HANDLE,
    show_event: HANDLE,
}

unsafe impl Send for SingleInstance {}
unsafe impl Sync for SingleInstance {}

impl SingleInstance {
    /// Returns `Some(SingleInstance)` if this is the first instance,
    /// or signals the existing instance and returns `None`.
    pub fn acquire() -> Option<Self> {
        unsafe {
            let mutex = CreateMutexW(None, true, w!("Global\\OptimizadorPC_Instancia")).ok()?;
            let err = windows::Win32::Foundation::GetLastError();
            if err.0 == ERROR_ALREADY_EXISTS {
                if let Ok(ev) = OpenEventW(
                    EVENT_MODIFY_STATE,
                    false,
                    w!("Global\\OptimizadorPC_Mostrar"),
                ) {
                    let _ = SetEvent(ev);
                    let _ = CloseHandle(ev);
                }
                let _ = CloseHandle(mutex);
                return None;
            }
            let show_event =
                CreateEventW(None, false, false, w!("Global\\OptimizadorPC_Mostrar")).ok()?;
            Some(Self {
                _mutex: mutex,
                show_event,
            })
        }
    }

    pub fn poll_show_request(&self) -> bool {
        unsafe { WaitForSingleObject(self.show_event, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.show_event);
            let _ = CloseHandle(self._mutex);
        }
    }
}

// --- CPU & RAM (language-independent Win32 APIs) ---

static LAST_CPU: Mutex<(u64, u64)> = Mutex::new((0, 0));

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

pub fn cpu_usage_pct() -> f32 {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok();
    if !ok {
        return 0.0;
    }
    let i = ft_to_u64(idle);
    let total = ft_to_u64(kernel).saturating_add(ft_to_u64(user));
    let mut guard = LAST_CPU.lock().unwrap();
    let (li, lt) = *guard;
    *guard = (i, total);
    if lt == 0 {
        return 0.0;
    }
    let d_idle = i.saturating_sub(li);
    let d_total = total.saturating_sub(lt);
    if d_total == 0 {
        return 0.0;
    }
    let busy = d_total.saturating_sub(d_idle);
    ((busy as f64 / d_total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

pub struct RamStats {
    pub load_pct: f32,
    pub total_bytes: u64,
    pub avail_bytes: u64,
}

pub fn ram_stats() -> RamStats {
    let mut ms = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ok = unsafe { GlobalMemoryStatusEx(&mut ms) }.is_ok();
    if !ok {
        return RamStats {
            load_pct: 0.0,
            total_bytes: 0,
            avail_bytes: 0,
        };
    }
    RamStats {
        load_pct: ms.dwMemoryLoad as f32,
        total_bytes: ms.ullTotalPhys,
        avail_bytes: ms.ullAvailPhys,
    }
}

/// Purges the Windows standby memory list (like ISLC). Returns freed bytes on success.
pub fn purge_standby_memory() -> Result<u64, u32> {
    let before = ram_stats().avail_bytes;
    let code = unsafe {
        let mut prev: u8 = 0;
        let _ = RtlAdjustPrivilege(13, 1, 0, &mut prev); // SeProfileSingleProcessPrivilege
        let mut cmd: i32 = 4; // MemoryPurgeStandbyList
        NtSetSystemInformation(80, &mut cmd, 4) // SystemMemoryListInformation
    };
    if code != 0 {
        return Err(code);
    }
    std::thread::sleep(std::time::Duration::from_millis(120));
    let after = ram_stats().avail_bytes;
    Ok(after.saturating_sub(before))
}

// --- Core Audio master volume ---

fn with_endpoint_volume<T>(f: impl FnOnce(&IAudioEndpointVolume) -> windows::core::Result<T>) -> Result<T, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| e.to_string())?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .map_err(|e| e.to_string())?;
        let vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| e.to_string())?;
        f(&vol).map_err(|e| e.to_string())
    }
}

pub fn get_master_volume() -> Result<(f32, bool), String> {
    with_endpoint_volume(|epv| unsafe {
        let level = epv.GetMasterVolumeLevelScalar()?;
        let muted = epv.GetMute()?.as_bool();
        Ok((level, muted))
    })
}

pub fn set_master_volume(level: f32) -> Result<(), String> {
    let v = level.clamp(0.0, 1.0);
    with_endpoint_volume(|epv| unsafe { epv.SetMasterVolumeLevelScalar(v, &GUID::zeroed()) })
}

pub fn set_master_mute(muted: bool) -> Result<(), String> {
    with_endpoint_volume(|epv| unsafe { epv.SetMute(muted, &GUID::zeroed()) })
}

// --- Process control ---

pub fn set_process_high_priority(pid: u32) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION, false, pid).map_err(|e| e.to_string())?;
        let res = SetPriorityClass(h, HIGH_PRIORITY_CLASS).map_err(|e| e.to_string());
        let _ = CloseHandle(h);
        res
    }
}

pub fn kill_process(pid: u32) -> Result<(), String> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, false, pid).map_err(|e| e.to_string())?;
        let res = TerminateProcess(h, 1).map_err(|e| e.to_string());
        let _ = CloseHandle(h);
        res
    }
}

// --- Shell helpers ---

pub fn shell_open(target: &str, params: Option<&str>) {
    let t: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
    let p: Option<Vec<u16>> =
        params.map(|s| s.encode_utf16().chain(std::iter::once(0)).collect());
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(t.as_ptr()),
            p.as_ref().map(|v| PCWSTR(v.as_ptr())).unwrap_or(PCWSTR::null()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn make_ico_rgba(turbo: bool) -> (Vec<u8>, u32, u32) {
    let size: u32 = 32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let (cr, cg, cb) = if turbo { (255u8, 140u8, 0u8) } else { (118u8, 185u8, 0u8) };
    // Bolt polygon matching original icon
    let poly: [(f32, f32); 6] = [
        (18.0, 4.0),
        (8.0, 18.0),
        (15.0, 18.0),
        (13.0, 28.0),
        (24.0, 13.0),
        (17.0, 13.0),
    ];
    let point_in_poly = |px: f32, py: f32| -> bool {
        let mut inside = false;
        let mut j = poly.len() - 1;
        for i in 0..poly.len() {
            let (xi, yi) = poly[i];
            let (xj, yj) = poly[j];
            if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi) {
                inside = !inside;
            }
            j = i;
        }
        inside
    };
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = fx - 16.0;
            let dy = fy - 16.0;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 15.0 {
                let alpha = if dist > 14.0 {
                    ((15.0 - dist) * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    255
                };
                if point_in_poly(fx, fy) {
                    rgba[idx] = 10;
                    rgba[idx + 1] = 13;
                    rgba[idx + 2] = 18;
                    rgba[idx + 3] = alpha;
                } else {
                    rgba[idx] = cr;
                    rgba[idx + 1] = cg;
                    rgba[idx + 2] = cb;
                    rgba[idx + 3] = alpha;
                }
            }
        }
    }
    (rgba, size, size)
}
