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
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowLongW, SetWindowLongW, GWL_EXSTYLE, SW_SHOWNORMAL, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attribute: i32,
    data: *mut std::ffi::c_void,
    size_of_data: usize,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
    fn GetProcAddress(module: *mut std::ffi::c_void, proc_name: *const u8) -> *mut std::ffi::c_void;
}

type SetWindowCompositionAttributeFn = unsafe extern "system" fn(
    hwnd: windows::Win32::Foundation::HWND,
    data: *mut WindowCompositionAttribData,
) -> i32;

unsafe fn call_set_window_composition_attribute(
    hwnd: windows::Win32::Foundation::HWND,
    data: *mut WindowCompositionAttribData,
) -> i32 {
    let dll: Vec<u16> = "user32.dll".encode_utf16().chain(std::iter::once(0)).collect();
    let hmod = GetModuleHandleW(dll.as_ptr());
    if hmod.is_null() {
        return 0;
    }
    let sym = b"SetWindowCompositionAttribute\0";
    let proc_addr = GetProcAddress(hmod, sym.as_ptr());
    if proc_addr.is_null() {
        return 0;
    }
    let func: SetWindowCompositionAttributeFn = std::mem::transmute(proc_addr);
    func(hwnd, data)
}

pub fn enable_glass_by_title(title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                // Dark native titlebar (Win10/11)
                let dark: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
                // Rounded corners on Win11 (DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2)
                let corner: i32 = 2;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(33),
                    &corner as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );
                // True frosted blur-behind glass (WCA_ACCENT_POLICY = 19, ACCENT_ENABLE_BLURBEHIND = 3)
                let mut accent = AccentPolicy {
                    accent_state: 3,
                    accent_flags: 0,
                    gradient_color: 0,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attribute: 19,
                    data: &mut accent as *mut _ as *mut _,
                    size_of_data: std::mem::size_of::<AccentPolicy>(),
                };
                let _ = call_set_window_composition_attribute(hwnd, &mut data);
            }
        }
    }
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRoundRectRgn(
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width_ellipse: i32,
        height_ellipse: i32,
    ) -> *mut std::ffi::c_void;
}

#[link(name = "user32")]
extern "system" {
    fn SetWindowRgn(
        hwnd: windows::Win32::Foundation::HWND,
        hrgn: *mut std::ffi::c_void,
        redraw: i32,
    ) -> i32;
    fn GetClientRect(
        hwnd: windows::Win32::Foundation::HWND,
        rect: *mut windows::Win32::Foundation::RECT,
    ) -> i32;
    fn GetDpiForWindow(hwnd: windows::Win32::Foundation::HWND) -> u32;
    fn SetWindowPos(
        hwnd: windows::Win32::Foundation::HWND,
        hwnd_insert_after: isize,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
}

const GWL_STYLE_IDX: windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX =
    windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX(-16);
const WS_POPUP: i32 = 0x8000_0000u32 as i32;
const WS_VISIBLE: i32 = 0x1000_0000;
const WS_CAPTION: i32 = 0x00C0_0000;
const WS_THICKFRAME: i32 = 0x0004_0000;
const WS_SYSMENU: i32 = 0x0008_0000;
const WS_MINIMIZEBOX: i32 = 0x0002_0000;
const WS_MAXIMIZEBOX: i32 = 0x0001_0000;
const WS_BORDER: i32 = 0x0080_0000;
const WS_DLGFRAME: i32 = 0x0040_0000;
const HWND_TOPMOST: isize = -1;
const SWP_NOSIZE: u32 = 0x0001;
const SWP_NOMOVE: u32 = 0x0002;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_FRAMECHANGED: u32 = 0x0020;

pub fn make_widget_overlay_by_title(title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                // Force pure borderless WS_POPUP (eliminates ghost white "Widget Opt... [X]" titlebar!)
                let style = GetWindowLongW(hwnd, GWL_STYLE_IDX);
                let strip = WS_CAPTION
                    | WS_THICKFRAME
                    | WS_SYSMENU
                    | WS_MINIMIZEBOX
                    | WS_MAXIMIZEBOX
                    | WS_BORDER
                    | WS_DLGFRAME;
                let new_style = (style & !strip) | WS_POPUP | WS_VISIBLE;
                SetWindowLongW(hwnd, GWL_STYLE_IDX, new_style);

                // Out of Alt+Tab and never steal focus from games
                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                SetWindowLongW(
                    hwnd,
                    GWL_EXSTYLE,
                    ex | (WS_EX_TOOLWINDOW.0 as i32) | (WS_EX_NOACTIVATE.0 as i32),
                );

                // Apply style change immediately and keep topmost
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );

                // Disable DWM non-client frame rendering completely (DWMWA_NCRENDERING_POLICY = 2, DWMNCRP_DISABLED = 1)
                let nc_disabled: i32 = 1;
                let _ = DwmSetWindowAttribute(
                    hwnd,
                    windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(2),
                    &nc_disabled as *const _ as *const _,
                    std::mem::size_of::<i32>() as u32,
                );

                // Frosted glass blur inside the exact rounded popup region
                let mut accent = AccentPolicy {
                    accent_state: 3,
                    accent_flags: 0,
                    gradient_color: 0,
                    animation_id: 0,
                };
                let mut data = WindowCompositionAttribData {
                    attribute: 19,
                    data: &mut accent as *mut _ as *mut _,
                    size_of_data: std::mem::size_of::<AccentPolicy>(),
                };
                let _ = call_set_window_composition_attribute(hwnd, &mut data);
                apply_round_region(hwnd, 16.0);
            }
        }
    }
}

pub fn update_widget_round_region_by_title(title: &str) {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) {
            if !hwnd.0.is_null() {
                apply_round_region(hwnd, 16.0);
            }
        }
    }
}

unsafe fn apply_round_region(hwnd: windows::Win32::Foundation::HWND, radius_logical: f32) {
    let mut client = windows::Win32::Foundation::RECT::default();
    if GetClientRect(hwnd, &mut client) != 0 {
        let cw = client.right - client.left;
        let ch = client.bottom - client.top;
        if cw > 0 && ch > 0 {
            let dpi = GetDpiForWindow(hwnd);
            let scale = if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 };
            let ellipse = (radius_logical * 2.0 * scale).round() as i32;
            let rgn = CreateRoundRectRgn(0, 0, cw + 1, ch + 1, ellipse, ellipse);
            if !rgn.is_null() {
                // System owns `rgn` after SetWindowRgn succeeds
                let _ = SetWindowRgn(hwnd, rgn, 1);
            }
        }
    }
}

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
