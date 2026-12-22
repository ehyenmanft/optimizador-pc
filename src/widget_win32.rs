//! Native Win32 layered floating widget (`UpdateLayeredWindow` with 32-bit premultiplied ARGB).
//! Completely independent from `winit` / `eframe` / OpenGL:
//! - Pixel-perfect anti-aliased rounded corners (zero black L-shape, zero black corners, zero ghost bar)
//! - Native smooth dragging via `WM_NCHITTEST -> HTCAPTION` (zero trembling)
//! - Dedicated background message loop (minimizing/closing main window never freezes it)
//! - Ultra-lightweight (<1 MB RAM, ~0% CPU)

use crate::models::{format_rate, TelemetrySnapshot};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetDC, ReleaseDC, SelectObject, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, DT_CENTER, DT_NOCLIP, DT_SINGLELINE, DT_VCENTER, HGDIOBJ, TRANSPARENT,
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetWindowRect, PeekMessageW, PostMessageW, RegisterClassW, SetTimer, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, CS_HREDRAW, CS_VREDRAW, HTCLIENT, HTCAPTION, MSG,
    PM_REMOVE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_CLOSE, WM_DESTROY, WM_EXITSIZEMOVE,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_SHOWWINDOW,
};

const W_FULL: i32 = 112;
const H_FULL: i32 = 478;
const W_MINI: i32 = 204;
const H_MINI: i32 = 38;
const RADIUS: f32 = 16.0;
const TIMER_ID: usize = 1;

const WM_USER_SYNC: u32 = 0x0400 + 42;

#[derive(Debug, Clone)]
pub enum WidgetEvent {
    OpenMain,
    PurgeRam,
    CloseWidget,
    Moved(f32, f32),
}

pub struct WidgetShared {
    pub telemetry: Arc<Mutex<TelemetrySnapshot>>,
    pub visible: AtomicBool,
    pub running: AtomicBool,
    pub minimized: AtomicBool,
    pub purge_busy: AtomicBool,
    pub purge_label: Mutex<String>,
    pub event_tx: Sender<WidgetEvent>,
    pub hwnd: Mutex<isize>,
    pub hover_btn: Mutex<u8>, // 0=none, 1=open, 2=min, 3=close, 4=purge
    pub init_pos: Mutex<Option<(i32, i32)>>,
}

pub struct WidgetHandle {
    shared: Arc<WidgetShared>,
    _thread: Option<JoinHandle<()>>,
}

impl WidgetHandle {
    pub fn start(
        telemetry: Arc<Mutex<TelemetrySnapshot>>,
        visible: bool,
        init_pos: Option<(f32, f32)>,
        event_tx: Sender<WidgetEvent>,
    ) -> Self {
        let pos_i32 = init_pos.map(|(x, y)| (x.round() as i32, y.round() as i32));
        let shared = Arc::new(WidgetShared {
            telemetry,
            visible: AtomicBool::new(visible),
            running: AtomicBool::new(true),
            minimized: AtomicBool::new(false),
            purge_busy: AtomicBool::new(false),
            purge_label: Mutex::new("Liberar".to_string()),
            event_tx,
            hwnd: Mutex::new(0),
            hover_btn: Mutex::new(0),
            init_pos: Mutex::new(pos_i32),
        });

        let s_thread = Arc::clone(&shared);
        let handle = thread::spawn(move || run_widget_thread(s_thread));

        Self {
            shared,
            _thread: Some(handle),
        }
    }

    pub fn set_visible(&self, show: bool) {
        self.shared.visible.store(show, Ordering::Relaxed);
        self.post_sync();
    }

    pub fn set_purge_state(&self, busy: bool, label: impl Into<String>) {
        self.shared.purge_busy.store(busy, Ordering::Relaxed);
        if let Ok(mut g) = self.shared.purge_label.lock() {
            *g = label.into();
        }
        self.post_sync();
    }

    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::Relaxed);
        if let Ok(g) = self.shared.hwnd.lock() {
            if *g != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(*g as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    fn post_sync(&self) {
        if let Ok(g) = self.shared.hwnd.lock() {
            if *g != 0 {
                unsafe {
                    let _ = PostMessageW(HWND(*g as *mut _), WM_USER_SYNC, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

impl Drop for WidgetHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

// Per-thread pointer to `WidgetShared` for the Win32 `WndProc` callback
thread_local! {
    static TLS_SHARED: std::cell::RefCell<Option<Arc<WidgetShared>>> = const { std::cell::RefCell::new(None) };
}

fn with_shared<R>(f: impl FnOnce(&WidgetShared) -> R) -> Option<R> {
    TLS_SHARED.with(|cell| cell.borrow().as_ref().map(|s| f(s)))
}

// Button hitboxes (logical coordinates inside widget)
fn btn_rect_open(w: i32) -> (i32, i32, i32, i32) {
    (w - 78, 8, w - 56, 28)
}
fn btn_rect_min(w: i32) -> (i32, i32, i32, i32) {
    (w - 54, 8, w - 32, 28)
}
fn btn_rect_close(w: i32) -> (i32, i32, i32, i32) {
    (w - 30, 8, w - 8, 28)
}
fn btn_rect_purge(w: i32) -> (i32, i32, i32, i32) {
    let cx = w / 2;
    (cx - 19, 412, cx + 19, 450)
}

fn in_rect(x: i32, y: i32, r: (i32, i32, i32, i32)) -> bool {
    x >= r.0 && x <= r.2 && y >= r.1 && y <= r.3
}

fn hit_button(x: i32, y: i32, w: i32, minimized: bool) -> u8 {
    if in_rect(x, y, btn_rect_open(w)) {
        1
    } else if in_rect(x, y, btn_rect_min(w)) {
        2
    } else if in_rect(x, y, btn_rect_close(w)) {
        3
    } else if !minimized && in_rect(x, y, btn_rect_purge(w)) {
        4
    } else {
        0
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_shared(|s| {
                if !s.running.load(Ordering::Relaxed) {
                    let _ = DestroyWindow(hwnd);
                    return;
                }
                if s.visible.load(Ordering::Relaxed) {
                    render_widget(hwnd, s);
                }
            });
            LRESULT(0)
        }
        WM_USER_SYNC => {
            with_shared(|s| {
                if s.visible.load(Ordering::Relaxed) {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    render_widget(hwnd, s);
                } else {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            });
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // Translate screen coords to client coords
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let lx = sx - wr.left;
            let ly = sy - wr.top;
            let is_btn = with_shared(|s| {
                let min = s.minimized.load(Ordering::Relaxed);
                let w = if min { W_MINI } else { W_FULL };
                hit_button(lx, ly, w, min) != 0
            })
            .unwrap_or(false);
            if is_btn {
                LRESULT(HTCLIENT as isize)
            } else {
                // Native smooth dragging anywhere on the widget background!
                LRESULT(HTCAPTION as isize)
            }
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_shared(|s| {
                let min = s.minimized.load(Ordering::Relaxed);
                let w = if min { W_MINI } else { W_FULL };
                let btn = hit_button(x, y, w, min);
                let mut prev = s.hover_btn.lock().unwrap();
                if *prev != btn {
                    *prev = btn;
                    drop(prev);
                    render_widget(hwnd, s);
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_shared(|s| {
                let min = s.minimized.load(Ordering::Relaxed);
                let w = if min { W_MINI } else { W_FULL };
                match hit_button(x, y, w, min) {
                    1 => {
                        let _ = s.event_tx.send(WidgetEvent::OpenMain);
                    }
                    2 => {
                        let next = !min;
                        s.minimized.store(next, Ordering::Relaxed);
                        let (nw, nh) = if next { (W_MINI, H_MINI) } else { (W_FULL, H_FULL) };
                        let _ = SetWindowPos(
                            hwnd,
                            HWND_TOPMOST,
                            0,
                            0,
                            nw,
                            nh,
                            SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        );
                        render_widget(hwnd, s);
                    }
                    3 => {
                        s.visible.store(false, Ordering::Relaxed);
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        let _ = s.event_tx.send(WidgetEvent::CloseWidget);
                    }
                    4 => {
                        if !s.purge_busy.load(Ordering::Relaxed) {
                            let _ = s.event_tx.send(WidgetEvent::PurgeRam);
                        }
                    }
                    _ => {}
                }
            });
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr).is_ok() {
                with_shared(|s| {
                    let _ = s.event_tx.send(WidgetEvent::Moved(wr.left as f32, wr.top as f32));
                });
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => LRESULT(0),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_widget_thread(shared: Arc<WidgetShared>) {
    TLS_SHARED.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&shared)));

    unsafe {
        let class_name = w!("OptimizadorPC_LayeredWidget_v5");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let (x, y) = shared
            .init_pos
            .lock()
            .ok()
            .and_then(|g| *g)
            .unwrap_or_else(|| (1240, 180));

        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            class_name,
            w!("Widget Optimizador PC"),
            WS_POPUP,
            x,
            y,
            W_FULL,
            H_FULL,
            None,
            None,
            None,
            None,
        ) else {
            return;
        };

        if let Ok(mut g) = shared.hwnd.lock() {
            *g = hwnd.0 as isize;
        }

        if shared.visible.load(Ordering::Relaxed) {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            render_widget(hwnd, &shared);
        }

        SetTimer(hwnd, TIMER_ID, 1000, None);

        let mut msg = MSG::default();
        while shared.running.load(Ordering::Relaxed) {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            thread::sleep(std::time::Duration::from_millis(16));
        }

        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = DestroyWindow(hwnd);
        if let Ok(mut g) = shared.hwnd.lock() {
            *g = 0;
        }
    }
}

// --- Software Anti-Aliased ARGB Renderer (Premultiplied BGRA for Win32 UpdateLayeredWindow) ---

struct Canvas {
    w: i32,
    h: i32,
    // BGRA premultiplied pixels (bottom-up or top-down DIB with negative height -> top-down!)
    px: Vec<u8>,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self {
            w,
            h,
            px: vec![0u8; (w * h * 4) as usize],
        }
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a <= 0.002 {
            return;
        }
        let sa = a.clamp(0.0, 1.0);
        let idx = ((y * self.w + x) * 4) as usize;
        let db = self.px[idx] as f32 / 255.0;
        let dg = self.px[idx + 1] as f32 / 255.0;
        let dr = self.px[idx + 2] as f32 / 255.0;
        let da = self.px[idx + 3] as f32 / 255.0;

        let sr = (r as f32 / 255.0) * sa;
        let sg = (g as f32 / 255.0) * sa;
        let sb = (b as f32 / 255.0) * sa;

        let inv = 1.0 - sa;
        let oa = sa + da * inv;
        let or_ = sr + dr * inv;
        let og = sg + dg * inv;
        let ob = sb + db * inv;

        self.px[idx] = (ob.clamp(0.0, 1.0) * 255.0) as u8;
        self.px[idx + 1] = (og.clamp(0.0, 1.0) * 255.0) as u8;
        self.px[idx + 2] = (or_.clamp(0.0, 1.0) * 255.0) as u8;
        self.px[idx + 3] = (oa.clamp(0.0, 1.0) * 255.0) as u8;
    }

    fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
        let qx = (px - cx).abs() - (hw - r);
        let qy = (py - cy).abs() - (hh - r);
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        let inside = qx.max(qy).min(0.0);
        outside + inside - r
    }

    fn fill_round_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, col: (u8, u8, u8, u8)) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let base_a = col.3 as f32 / 255.0;
        for y in y0.floor() as i32..=y1.ceil() as i32 {
            for x in x0.floor() as i32..=x1.ceil() as i32 {
                let d = Self::sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, cx, cy, hw, hh, r);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a * cov);
                }
            }
        }
    }

    fn stroke_round_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        r: f32,
        width: f32,
        col: (u8, u8, u8, u8),
    ) {
        let cx = (x0 + x1) * 0.5;
        let cy = (y0 + y1) * 0.5;
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let base_a = col.3 as f32 / 255.0;
        let half_w = width * 0.5;
        for y in (y0 - 2.0).floor() as i32..=(y1 + 2.0).ceil() as i32 {
            for x in (x0 - 2.0).floor() as i32..=(x1 + 2.0).ceil() as i32 {
                let d = Self::sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, cx, cy, hw, hh, r).abs() - half_w;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a * cov);
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, col: (u8, u8, u8, u8)) {
        let base_a = col.3 as f32 / 255.0;
        for y in (cy - r - 2.0).floor() as i32..=(cy + r + 2.0).ceil() as i32 {
            for x in (cx - r - 2.0).floor() as i32..=(cx + r + 2.0).ceil() as i32 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt() - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a * cov);
                }
            }
        }
    }

    fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, col: (u8, u8, u8, u8)) {
        let base_a = col.3 as f32 / 255.0;
        let hw = width * 0.5;
        for y in (cy - r - hw - 2.0).floor() as i32..=(cy + r + hw + 2.0).ceil() as i32 {
            for x in (cx - r - hw - 2.0).floor() as i32..=(cx + r + hw + 2.0).ceil() as i32 {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = ((dx * dx + dy * dy).sqrt() - r).abs() - hw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a * cov);
                }
            }
        }
    }

    fn draw_pie(&mut self, cx: f32, cy: f32, pct: Option<f32>, base: (u8, u8, u8), warn_at: f32, alert_at: f32) {
        let r_ring = 20.5;
        let ring_w = 5.0;
        // Inner dark plate + subtle track ring
        self.fill_circle(cx, cy, r_ring, (0, 0, 0, 68));
        self.stroke_circle(cx, cy, r_ring, ring_w, (255, 255, 255, 36));

        let Some(raw) = pct else { return };
        if raw < 1.0 {
            return;
        }
        let v = raw.clamp(1.0, 100.0);
        let col = if v >= alert_at {
            (239, 68, 68)
        } else if v >= warn_at {
            (245, 158, 11)
        } else {
            base
        };
        let sweep = (v / 100.0) * TAU;
        let hw = ring_w * 0.5;
        let lim = (r_ring + hw + 2.0).ceil() as i32;
        for dy in -lim..=lim {
            for dx in -lim..=lim {
                let px = cx + dx as f32 + 0.5 - cx;
                let py = cy + dy as f32 + 0.5 - cy;
                let dist = (px * px + py * py).sqrt();
                let mut angle = py.atan2(px) + FRAC_PI_2;
                if angle < 0.0 {
                    angle += TAU;
                }
                if angle <= sweep {
                    // Inner translucent wedge fill
                    if dist <= r_ring - hw + 0.5 {
                        let cov = (r_ring - hw + 0.5 - dist).clamp(0.0, 1.0);
                        self.blend_px(
                            cx as i32 + dx,
                            cy as i32 + dy,
                            col.0,
                            col.1,
                            col.2,
                            0.20 * cov,
                        );
                    }
                    // Smooth outer arc ring
                    let d_ring = (dist - r_ring).abs() - hw;
                    let cov = (0.5 - d_ring).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        self.blend_px(cx as i32 + dx, cy as i32 + dy, col.0, col.1, col.2, cov);
                    }
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, col: (u8, u8, u8, u8)) {
        let base_a = col.3 as f32 / 255.0;
        let min_x = x0.min(x1) - width - 1.0;
        let max_x = x0.max(x1) + width + 1.0;
        let min_y = y0.min(y1) - width - 1.0;
        let max_y = y0.max(y1) + width + 1.0;
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = (vx * vx + vy * vy).max(0.0001);
        let hw = width * 0.5;
        for y in min_y.floor() as i32..=max_y.ceil() as i32 {
            for x in min_x.floor() as i32..=max_x.ceil() as i32 {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let t = (((px - x0) * vx + (py - y0) * vy) / len2).clamp(0.0, 1.0);
                let dx = px - (x0 + t * vx);
                let dy = py - (y0 + t * vy);
                let d = (dx * dx + dy * dy).sqrt() - hw;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a * cov);
                }
            }
        }
    }

    fn fill_polygon(&mut self, pts: &[(f32, f32)], col: (u8, u8, u8, u8)) {
        let min_x = pts.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor() as i32;
        let max_x = pts.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as i32;
        let min_y = pts.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor() as i32;
        let max_y = pts.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as i32;
        let base_a = col.3 as f32 / 255.0;
        let n = pts.len();
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let mut inside = false;
                let mut j = n - 1;
                for i in 0..n {
                    let (xi, yi) = pts[i];
                    let (xj, yj) = pts[j];
                    if ((yi > py) != (yj > py)) && (px < (xj - xi) * (py - yi) / (yj - yi) + xi) {
                        inside = !inside;
                    }
                    j = i;
                }
                if inside {
                    self.blend_px(x, y, col.0, col.1, col.2, base_a);
                }
            }
        }
    }
}

unsafe fn draw_text(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    text: &str,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color_rgb: (u8, u8, u8),
    font: HGDIOBJ,
    left_align: bool,
) {
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(
        hdc,
        COLORREF(color_rgb.0 as u32 | ((color_rgb.1 as u32) << 8) | ((color_rgb.2 as u32) << 16)),
    );
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut rc = RECT {
        left: x0,
        top: y0,
        right: x1,
        bottom: y1,
    };
    let flags = if left_align {
        DT_VCENTER | DT_SINGLELINE | DT_NOCLIP
    } else {
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP
    };
    DrawTextW(hdc, &mut wide, &mut rc, flags);
    SelectObject(hdc, old);
}

unsafe fn render_widget(hwnd: HWND, shared: &WidgetShared) {
    let min = shared.minimized.load(Ordering::Relaxed);
    let (w, h) = if min { (W_MINI, H_MINI) } else { (W_FULL, H_FULL) };
    let hover = *shared.hover_btn.lock().unwrap_or_else(|e| e.into_inner());
    let snap = shared
        .telemetry
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    let purge_busy = shared.purge_busy.load(Ordering::Relaxed);
    let purge_label = shared
        .purge_label
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Liberar".to_string());

    let mut cv = Canvas::new(w, h);

    // Frosted dark glass rounded background + subtle glass border
    cv.fill_round_rect(1.0, 1.0, (w - 1) as f32, (h - 1) as f32, RADIUS, (14, 19, 28, 228));
    // Subtle top specular glass sheen
    cv.fill_round_rect(2.0, 2.0, (w - 2) as f32, 24.0, RADIUS - 1.0, (255, 255, 255, 10));
    cv.stroke_round_rect(1.0, 1.0, (w - 1) as f32, (h - 1) as f32, RADIUS, 1.0, (255, 255, 255, 44));

    // Top button hover pills
    let draw_btn_hover = |cv: &mut Canvas, r: (i32, i32, i32, i32)| {
        cv.fill_round_rect(r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32, 5.0, (255, 255, 255, 40));
    };
    if hover == 1 {
        draw_btn_hover(&mut cv, btn_rect_open(w));
    } else if hover == 2 {
        draw_btn_hover(&mut cv, btn_rect_min(w));
    } else if hover == 3 {
        draw_btn_hover(&mut cv, btn_rect_close(w));
    }

    // Open panel icon
    let oc = ((btn_rect_open(w).0 + btn_rect_open(w).2) as f32 * 0.5, 18.0);
    let ocol = if hover == 1 { (245, 248, 252, 255) } else { (165, 175, 190, 255) };
    cv.stroke_round_rect(oc.0 - 4.0, oc.1 - 3.5, oc.0 + 3.5, oc.1 + 4.0, 1.0, 1.2, ocol);
    cv.draw_line(oc.0 - 0.5, oc.1 + 0.5, oc.0 + 4.5, oc.1 - 4.5, 1.2, ocol);
    cv.draw_line(oc.0 + 1.0, oc.1 - 4.5, oc.0 + 4.5, oc.1 - 4.5, 1.2, ocol);
    cv.draw_line(oc.0 + 4.5, oc.1 - 4.5, oc.0 + 4.5, oc.1 - 1.0, 1.2, ocol);

    // Minimize / restore icon
    let mc = ((btn_rect_min(w).0 + btn_rect_min(w).2) as f32 * 0.5, 18.0);
    let mcol = if hover == 2 { (245, 248, 252, 255) } else { (165, 175, 190, 255) };
    if min {
        cv.stroke_round_rect(mc.0 - 4.0, mc.1 - 4.0, mc.0 + 4.0, mc.1 + 4.0, 1.0, 1.2, mcol);
    } else {
        cv.draw_line(mc.0 - 4.5, mc.1 + 1.0, mc.0 + 4.5, mc.1 + 1.0, 1.3, mcol);
    }

    // Close icon (X)
    let xc = ((btn_rect_close(w).0 + btn_rect_close(w).2) as f32 * 0.5, 18.0);
    let xcol = if hover == 3 { (248, 113, 113, 255) } else { (165, 175, 190, 255) };
    cv.draw_line(xc.0 - 3.8, xc.1 - 3.8, xc.0 + 3.8, xc.1 + 3.8, 1.3, xcol);
    cv.draw_line(xc.0 + 3.8, xc.1 - 3.8, xc.0 - 3.8, xc.1 + 3.8, 1.3, xcol);

    let cx = w as f32 * 0.5;
    if !min {
        cv.draw_pie(cx, 58.0, Some(snap.cpu_pct), (118, 185, 0), 78.0, 90.0);
        cv.draw_pie(cx, 128.0, Some(snap.ram_pct), (56, 189, 248), 80.0, 92.0);
        cv.draw_pie(cx, 198.0, snap.gpu_pct, (167, 139, 250), 80.0, 92.0);
        cv.draw_pie(cx, 268.0, snap.temp_c, (245, 158, 11), 72.0, 84.0);
        let disk_opt = if snap.disk_total_bytes > 0 { Some(snap.disk_pct) } else { None };
        cv.draw_pie(cx, 338.0, disk_opt, (20, 184, 166), 80.0, 90.0);

        // Separator line
        cv.draw_line(18.0, 381.0, (w - 18) as f32, 381.0, 1.0, (255, 255, 255, 32));

        // Download arrow icon
        let ax = 26.0;
        let ay = 396.0;
        cv.draw_line(ax, ay - 3.8, ax, ay + 3.2, 1.3, (154, 164, 178, 255));
        cv.draw_line(ax - 2.8, ay + 0.8, ax, ay + 3.8, 1.3, (154, 164, 178, 255));
        cv.draw_line(ax + 2.8, ay + 0.8, ax, ay + 3.8, 1.3, (154, 164, 178, 255));

        // Pulsing green RAM purge button
        let pcy = 431.0;
        cv.fill_circle(cx, pcy, 17.5, (11, 14, 20, 255));
        cv.stroke_circle(cx, pcy, 17.5, 1.0, (255, 255, 255, 65));
        let cap_r = if purge_busy { 12.0 } else { 14.0 };
        let cap_col = if hover == 4 { (154, 224, 34, 255) } else { (118, 185, 0, 255) };
        cv.fill_circle(cx, pcy, cap_r, cap_col);
        let bolt = [
            (cx + 1.5, pcy - 7.0),
            (cx - 4.2, pcy + 1.0),
            (cx - 0.4, pcy + 1.0),
            (cx - 1.5, pcy + 7.0),
            (cx + 4.2, pcy - 1.0),
            (cx + 0.4, pcy - 1.0),
        ];
        cv.fill_polygon(&bolt, (14, 20, 6, 255));
    }

    // Create top-down 32-bit DIB section
    let screen_dc = GetDC(None);
    let mem_dc = CreateCompatibleDC(screen_dc);

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let Ok(hbmp) = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);
        return;
    };
    let old_bmp = SelectObject(mem_dc, hbmp);

    // Copy our anti-aliased premultiplied BGRA pixels into the DIB
    std::ptr::copy_nonoverlapping(cv.px.as_ptr(), bits as *mut u8, cv.px.len());

    // Render crisp Segoe UI text directly with GDI (alpha channel restored cleanly afterward!)
    let font_val = CreateFontW(-11, 0, 0, 0, 700, 0, 0, 0, 0, 0, 0, 5, 0, w!("Segoe UI"));
    let font_lbl = CreateFontW(-10, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, w!("Segoe UI"));
    let font_mini = CreateFontW(-11, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, w!("Segoe UI"));

    if min {
        let txt = format!("CPU {:.0}% · RAM {:.0}%", snap.cpu_pct, snap.ram_pct);
        draw_text(mem_dc, &txt, 10, 0, w - 82, h, (183, 240, 81), HGDIOBJ(font_mini.0), true);
    } else {
        let pies: [(i32, String, &str); 5] = [
            (58, format!("{:.0}%", snap.cpu_pct), "CPU"),
            (128, format!("{:.0}%", snap.ram_pct), "RAM"),
            (
                198,
                snap.gpu_pct.map(|g| format!("{g:.0}%")).unwrap_or_else(|| "N/D".to_string()),
                "GPU",
            ),
            (
                268,
                snap.temp_c.map(|t| format!("{t:.0}°C")).unwrap_or_else(|| "N/D".to_string()),
                "TEMP",
            ),
            (
                338,
                if snap.disk_total_bytes > 0 {
                    format!("{:.0}%", snap.disk_pct)
                } else {
                    "--%".to_string()
                },
                "DISCOS",
            ),
        ];
        for (py, val, lbl) in &pies {
            draw_text(mem_dc, val, 0, py - 10, w, py + 10, (242, 246, 252), HGDIOBJ(font_val.0), false);
            draw_text(mem_dc, lbl, 0, py + 23, w, py + 37, (154, 164, 178), HGDIOBJ(font_lbl.0), false);
        }
        let rate = format_rate(snap.net_down_bps);
        draw_text(mem_dc, &rate, 32, 386, w - 6, 406, (165, 175, 190), HGDIOBJ(font_lbl.0), true);
        draw_text(mem_dc, &purge_label, 0, 452, w, 470, (165, 175, 190), HGDIOBJ(font_lbl.0), false);
    }

    // GDI DrawTextW zeroes alpha on touched pixels inside the opaque rounded interior.
    // Restore alpha = 230 on any pixel where GDI drew text (non-zero RGB inside the rounded box).
    let buf = std::slice::from_raw_parts_mut(bits as *mut u8, cv.px.len());
    let hw = w as f32 * 0.5;
    let hh = h as f32 * 0.5;
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            if buf[idx + 3] == 0 && (buf[idx] | buf[idx + 1] | buf[idx + 2]) != 0 {
                let d = Canvas::sd_round_rect(x as f32 + 0.5, y as f32 + 0.5, hw, hh, hw - 1.0, hh - 1.0, RADIUS);
                if d < 0.0 {
                    buf[idx + 3] = 255;
                }
            }
        }
    }

    let _ = DeleteObject(font_val);
    let _ = DeleteObject(font_lbl);
    let _ = DeleteObject(font_mini);

    // Push premultiplied ARGB bitmap to Windows DWM
    let mut wr = RECT::default();
    let _ = GetWindowRect(hwnd, &mut wr);
    let dst_pt = POINT { x: wr.left, y: wr.top };
    let src_pt = POINT { x: 0, y: 0 };
    let sz = SIZE { cx: w, cy: h };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let mut cr = RECT::default();
    let _ = GetClientRect(hwnd, &mut cr);
    let _ = UpdateLayeredWindow(
        hwnd,
        screen_dc,
        Some(&dst_pt),
        Some(&sz),
        mem_dc,
        Some(&src_pt),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );

    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(hbmp);
    let _ = DeleteDC(mem_dc);
    let _ = ReleaseDC(None, screen_dc);
}
