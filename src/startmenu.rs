//! The start menu popup: its window, state, animation and input. How it looks is in
//! `render_menu.rs`, the plain-number layout maths in `menu_math.rs`.
//!
//! The popup is a second top-level window that lives on the bar's UI thread and is created when
//! it opens and destroyed when its close animation ends. It has its own `Gfx` (a window render
//! target belongs to one window) and its own thread-local state, following the same rule as
//! `bar.rs`: never hold the state borrow across a Win32 call that can dispatch messages. That
//! matters here because the open animation resizes the window every frame, and `SetWindowPos`
//! sends `WM_SIZE` straight back into our window procedure.
//!
//! **Open animation:** one spring (`open`, 0 -> 1) drives everything. The window grows from the
//! bar's edge like a drawer (see `menu_math::content_offset`) and fades in. Closing runs the same
//! spring back to 0 and destroys the window when it arrives.
//!
//! **Closing:** Esc, losing activation (clicking another window), picking an app, or any click on
//! the bar. The bar is a no-activate window, so clicking it does not deactivate the popup; the bar
//! calls `close`/`toggle` itself.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_ESCAPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, CS_DROPSHADOW, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, WA_INACTIVE, WM_ACTIVATE, WM_DESTROY, WM_ERASEBKGND,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::apps::{self, App};
use crate::gfx::Gfx;
use crate::menu_math as math;
use crate::render_menu;
use crate::theme;
use crate::util::{log, scale};

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 16;
/// The app list is re-read from Windows when it is older than this, so newly installed apps
/// show up without restarting the bar.
const APPS_MAX_AGE: Duration = Duration::from_secs(300);
/// Rows scrolled per mouse-wheel notch.
const WHEEL_ROWS: f32 = 3.0;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

// ---------------------------------------------------------------------------------------------
// App list cache
// ---------------------------------------------------------------------------------------------

thread_local! {
    static APP_CACHE: RefCell<Option<(Instant, Vec<App>)>> = const { RefCell::new(None) };
}

/// The cached app list, re-enumerated when missing or stale.
///
/// TODO: enumerating `shell:AppsFolder` can take a few hundred milliseconds on a machine with many
/// apps and currently blocks the UI thread. `warm_up` hides that on the first open; moving the
/// enumeration to a worker thread would remove it entirely.
fn cached_apps() -> Vec<App> {
    let fresh = APP_CACHE.with(|cache| {
        cache
            .borrow()
            .as_ref()
            .filter(|(when, _)| when.elapsed() < APPS_MAX_AGE)
            .map(|(_, apps)| apps.clone())
    });
    if let Some(apps) = fresh {
        return apps;
    }
    let apps = apps::list();
    APP_CACHE.with(|cache| *cache.borrow_mut() = Some((Instant::now(), apps.clone())));
    apps
}

/// Fill the app cache ahead of the first open. Called once shortly after the bar starts.
pub fn warm_up() {
    let _ = cached_apps();
}

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

struct Popup {
    gfx: Gfx,
    apps: Vec<App>,
    edge: Edge,
    scale: f32,
    /// Top-left of the popup on screen where it touches the bar. For a popup above the bar
    /// (`Edge::Bottom`) `anchor_y` is the *bottom* of the popup.
    anchor_x: i32,
    anchor_y: i32,
    width: f32,
    full_h: f32,
    /// Current window size in pixels, updated by `WM_SIZE`.
    client_w: f32,
    client_h: f32,

    /// 0 = closed, 1 = fully open.
    open: Spring,
    closing: bool,

    scroll: Spring,
    /// Last mouse position in client pixels; `None` when the pointer is outside.
    mouse: Option<(f32, f32)>,
    hover: Option<usize>,
    /// The highlight bar follows the hovered row with a spring (in list pixels, scroll excluded).
    highlight_y: Spring,
    highlight_alpha: f32,

    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

/// What `step` tells the window procedure to do.
struct Step {
    keep_going: bool,
    destroy: bool,
    window: (i32, i32, i32, i32),
}

impl Popup {
    /// Top of the list area in content coordinates (just below the header).
    fn list_top(&self) -> f32 {
        theme::POPUP_HEADER * self.scale
    }

    fn row_h(&self) -> f32 {
        theme::POPUP_ROW * self.scale
    }

    fn pad(&self) -> f32 {
        theme::POPUP_PAD * self.scale
    }

    fn view_h(&self) -> f32 {
        math::view_height(self.full_h, self.list_top(), self.pad())
    }

    fn max_scroll(&self) -> f32 {
        math::max_scroll(self.apps.len(), self.row_h(), self.view_h())
    }

    /// Height of the visible part of the window right now.
    fn window_height(&self) -> f32 {
        math::reveal_height(self.full_h, self.open.value).max(1.0)
    }

    /// Vertical shift of the content inside the window (see `menu_math::content_offset`).
    fn content_offset(&self) -> f32 {
        math::content_offset(self.full_h, self.window_height(), self.edge == Edge::Top)
    }

    fn row_under_mouse(&self) -> Option<usize> {
        let (x, y) = self.mouse?;
        if x < 0.0 || x >= self.width {
            return None;
        }
        let list_y = y - self.content_offset() - self.list_top();
        if list_y >= self.view_h() {
            return None;
        }
        math::row_at(list_y, self.scroll.value, self.row_h(), self.apps.len())
    }

    /// Advance animations by the real time since the last frame.
    fn step(&mut self) -> Step {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;

        self.open.update(dt);
        self.scroll.target = math::clamp_scroll(self.scroll.target, self.max_scroll());
        self.scroll.update(dt);

        let hovered = self.row_under_mouse();
        if hovered != self.hover {
            // First hover after nothing: the bar appears on the row instead of flying in from
            // wherever it was last time.
            if self.hover.is_none() {
                if let Some(row) = hovered {
                    self.highlight_y.snap(row as f32 * self.row_h());
                }
            }
            self.hover = hovered;
        }
        if let Some(row) = self.hover {
            self.highlight_y.target = row as f32 * self.row_h();
        }
        self.highlight_y.update(dt);
        let alpha_target = if self.hover.is_some() { 1.0 } else { 0.0 };
        let fading = approach(&mut self.highlight_alpha, alpha_target, 18.0, dt);

        let destroy = self.closing && self.open.value <= 0.01;
        let animating = !self.open.settled(0.002)
            || !self.scroll.settled(0.3)
            || !self.highlight_y.settled(0.3)
            || fading;

        let h = self.window_height().round() as i32;
        let y = match self.edge {
            Edge::Top => self.anchor_y,
            Edge::Bottom => self.anchor_y - h,
        };
        Step {
            keep_going: animating || self.closing,
            destroy,
            window: (self.anchor_x, y, self.width.round() as i32, h),
        }
    }

    unsafe fn paint(&mut self, hwnd: HWND) {
        if self.client_w < 1.0 || self.client_h < 1.0 {
            return;
        }
        let (width, height, scale) = (self.client_w as u32, self.client_h as u32, self.scale);
        let master = ease_out_cubic(self.open.value);

        // The scene borrows the app list; `gfx` is a different field, so both borrows can live.
        let scene = render_menu::Scene {
            apps: &self.apps,
            scale,
            width: self.width,
            full_h: self.full_h,
            offset: self.content_offset(),
            edge: self.edge,
            row_h: self.row_h(),
            pad: self.pad(),
            list_top: self.list_top(),
            view_h: self.view_h(),
            scroll: self.scroll.value,
            max_scroll: self.max_scroll(),
            hover: self.hover,
            highlight_y: self.highlight_y.value,
            highlight_alpha: self.highlight_alpha,
        };
        let result = self
            .gfx
            .frame(hwnd, width, height, master, scale, |canvas| unsafe {
                render_menu::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("start menu draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut Popup) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

// ---------------------------------------------------------------------------------------------
// Public entry points (called by the bar)
// ---------------------------------------------------------------------------------------------

/// Open the popup if it is closed (or closing), close it if it is open.
pub unsafe fn toggle(bar: HWND, edge: Edge) {
    match with_state(|popup| popup.closing) {
        Some(false) => begin_close(),
        Some(true) => reopen(),
        None => open(bar, edge),
    }
}

/// Start the close animation if the popup is open. Safe to call at any time.
pub fn close() {
    begin_close();
}

fn begin_close() {
    let existed = with_state(|popup| {
        popup.closing = true;
        popup.open.target = 0.0;
    });
    if existed.is_some() {
        request_frame_for_current();
    }
}

fn reopen() {
    with_state(|popup| {
        popup.closing = false;
        popup.open.target = 1.0;
    });
    request_frame_for_current();
}

// ---------------------------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------------------------

thread_local! {
    /// The popup's window handle, kept outside `STATE` so timers can be started without a borrow.
    static POPUP_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn current_hwnd() -> Option<HWND> {
    let raw = POPUP_HWND.with(|cell| cell.get());
    (raw != 0).then(|| HWND(raw as *mut std::ffi::c_void))
}

fn request_frame_for_current() {
    if let Some(hwnd) = current_hwnd() {
        unsafe { request_frame(hwnd) };
    }
}

unsafe fn ensure_class(instance: HINSTANCE) -> Result<()> {
    if CLASS_REGISTERED.load(Ordering::Relaxed) {
        return Ok(());
    }
    let class = WNDCLASSW {
        // CS_DROPSHADOW adds the system shadow; it is cheap and separates the popup from the desktop.
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        lpszClassName: w!("ShellBarStartMenu"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(Error::from_thread());
    }
    CLASS_REGISTERED.store(true, Ordering::Relaxed);
    Ok(())
}

unsafe fn open(bar: HWND, edge: Edge) {
    if let Err(error) = try_open(bar, edge) {
        log(&format!("start menu failed to open: {error}"));
    }
}

unsafe fn try_open(bar: HWND, edge: Edge) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
    ensure_class(instance)?;

    let dpi = GetDpiForWindow(bar).max(96);
    let s = dpi as f32 / 96.0;

    // Where the bar is, and how much room the monitor's work area leaves around it.
    let mut bar_rect = RECT::default();
    GetWindowRect(bar, &mut bar_rect)?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
    let work_h = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        (info.rcWork.bottom - info.rcWork.top) as f32
    } else {
        theme::POPUP_MAX_HEIGHT * s
    };

    let apps = cached_apps();
    let pad = theme::POPUP_PAD * s;
    let max_h = (theme::POPUP_MAX_HEIGHT * s).min(work_h - 2.0 * pad);
    let full_h = math::popup_height(
        apps.len(),
        theme::POPUP_ROW * s,
        theme::POPUP_HEADER * s,
        pad,
        max_h,
    );
    let width = theme::POPUP_WIDTH * s;

    // Line the popup up with the bar's start button, and keep it on the monitor.
    let margin = scale(theme::MARGIN_X as i32, dpi);
    let anchor_x = (bar_rect.left + margin)
        .min(info.rcWork.right - width as i32)
        .max(bar_rect.left);
    let anchor_y = match edge {
        Edge::Top => bar_rect.bottom,
        Edge::Bottom => bar_rect.top,
    };

    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        w!("ShellBarStartMenu"),
        w!("ShellBar Start"),
        WS_POPUP,
        anchor_x,
        anchor_y,
        width as i32,
        1,
        None,
        None,
        Some(instance),
        None,
    )?;

    let gfx = match Gfx::new(dpi) {
        Ok(gfx) => gfx,
        Err(error) => {
            // Don't leave an invisible window behind.
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
    };

    let mut open_spring = Spring::new(0.0);
    open_spring.target = 1.0;
    let popup = Popup {
        gfx,
        apps,
        edge,
        scale: s,
        anchor_x,
        anchor_y,
        width,
        full_h,
        client_w: width,
        client_h: 1.0,
        open: open_spring,
        closing: false,
        scroll: Spring::new(0.0),
        mouse: None,
        hover: None,
        highlight_y: Spring::new(0.0),
        highlight_alpha: 0.0,
        last_frame: Instant::now(),
        frame_timer: false,
        tracking_mouse: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(popup));
    POPUP_HWND.with(|cell| cell.set(hwnd.0 as isize));

    // Shown at one pixel tall; the first frame grows it. Activated so Esc and click-away work.
    let y = match edge {
        Edge::Top => anchor_y,
        Edge::Bottom => anchor_y - 1,
    };
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        anchor_x,
        y,
        width as i32,
        1,
        SWP_SHOWWINDOW,
    );
    let _ = SetForegroundWindow(hwnd);
    request_frame(hwnd);
    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            with_state(|popup| popup.paint(hwnd));
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|popup| {
                popup.client_w = width as f32;
                popup.client_h = height as f32;
                popup.gfx.resize(width, height);
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == FRAME_TIMER {
                on_frame(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            on_mouse_move(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_state(|popup| {
                popup.tracking_mouse = false;
                popup.mouse = None;
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The wheel delta is the high word of WPARAM, signed, in multiples of 120.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            with_state(|popup| {
                let step = f32::from(delta) / 120.0 * WHEEL_ROWS * popup.row_h();
                popup.scroll.target =
                    math::clamp_scroll(popup.scroll.target - step, popup.max_scroll());
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            on_click(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_ESCAPE.0 {
                begin_close();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Clicked another window (or the desktop): same as dismissing a menu.
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                begin_close();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            POPUP_HWND.with(|cell| cell.set(0));
            STATE.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    slot.take();
                }
            });
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------------------------
// Frames and input
// ---------------------------------------------------------------------------------------------

unsafe fn request_frame(hwnd: HWND) {
    let start_timer = with_state(|popup| {
        let first = !popup.frame_timer;
        popup.frame_timer = true;
        if first {
            popup.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let Some(step) = with_state(|popup| popup.step()) else {
        return;
    };
    if step.destroy {
        let _ = DestroyWindow(hwnd);
        return;
    }

    // Resizing sends WM_SIZE to us, so no state borrow may be held here.
    let (x, y, width, height) = step.window;
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    with_state(|popup| popup.paint(hwnd));

    if !step.keep_going {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|popup| popup.frame_timer = false);
    }
}

/// Client coordinates are two signed 16-bit values packed into LPARAM.
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

unsafe fn on_mouse_move(hwnd: HWND, lparam: LPARAM) {
    let position = mouse_position(lparam);
    let start_tracking = with_state(|popup| {
        popup.mouse = Some(position);
        let first = !popup.tracking_mouse;
        popup.tracking_mouse = true;
        first
    })
    .unwrap_or(false);

    // Ask Windows to tell us when the pointer leaves, so the highlight can fade out.
    if start_tracking {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut track);
    }
    request_frame(hwnd);
}

unsafe fn on_click(hwnd: HWND) {
    // Find the app under the pointer, then drop the borrow before launching anything.
    let chosen = with_state(|popup| {
        popup
            .row_under_mouse()
            .and_then(|row| popup.apps.get(row).cloned())
    })
    .flatten();
    let Some(app) = chosen else {
        return;
    };

    if let Err(message) = apps::launch(&app) {
        log(&format!("start menu: {message}"));
    }
    begin_close();
    request_frame(hwnd);
}
