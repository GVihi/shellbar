//! The network flyout: its window, animation and input. How it looks is in `render_network.rs`,
//! the system calls in `network.rs`.
//!
//! It works like the other popups: its own window, `Gfx` and thread-local state, sliding out from
//! the bar's edge, never holding the state borrow across a Win32 call that can dispatch messages.
//! It closes on Esc, on losing activation and on a click elsewhere on the bar.
//!
//! Clicking a saved network (or Enter on it) connects. A network that was never joined opens the
//! Windows Wi-Fi settings, which handle the password. While open, the list refreshes every two
//! seconds.

use std::cell::{Cell, RefCell};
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
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, CS_DROPSHADOW, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNORMAL, WA_INACTIVE, WM_ACTIVATE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::gfx::Gfx;
use crate::menu_math::{self as math, content_offset, reveal_height};
use crate::network::{self, Unavailable};
use crate::network_logic::{self, Choice, Status, Wifi};
use crate::render_network::{self, Areas};
use crate::theme;
use crate::util::{log, scale};

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const POLL_TIMER: usize = 2;
const FRAME_MS: u32 = 16;
const POLL_MS: u32 = 2000;
/// A connection that has not shown up after this long is reported as failed.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

struct Pending {
    name: String,
    since: Instant,
    failed: bool,
}

struct Flyout {
    gfx: Gfx,
    edge: Edge,
    scale: f32,
    anchor_x: i32,
    anchor_y: i32,
    width: f32,
    full_h: f32,
    client_w: f32,
    client_h: f32,
    open: Spring,
    closing: bool,

    status: Status,
    networks: std::result::Result<Vec<Wifi>, Unavailable>,
    pending: Option<Pending>,
    scroll: Spring,
    mouse: Option<(f32, f32)>,
    focus: Option<usize>,
    keyboard_mode: bool,
    button_glow: f32,

    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

impl Flyout {
    fn window_height(&self) -> f32 {
        reveal_height(self.full_h, self.open.value).max(1.0)
    }

    fn content_offset(&self) -> f32 {
        content_offset(self.full_h, self.window_height(), self.edge == Edge::Top)
    }

    fn areas(&self) -> Areas {
        Areas::compute(self.width, self.scale)
    }

    fn count(&self) -> usize {
        self.networks.as_ref().map_or(0, Vec::len)
    }

    fn row_h(&self) -> f32 {
        theme::NETWORK_ROW * self.scale
    }

    fn max_scroll(&self) -> f32 {
        math::max_scroll(self.count(), self.row_h(), self.areas().list.h())
    }

    fn row_under_mouse(&self) -> Option<usize> {
        let (x, y) = self.mouse?;
        let y = y - self.content_offset();
        let list = self.areas().list;
        if !list.contains(x, y) {
            return None;
        }
        math::row_at(y - list.t, self.scroll.value, self.row_h(), self.count())
    }

    fn button_under_mouse(&self) -> bool {
        self.mouse
            .is_some_and(|(x, y)| self.areas().button.contains(x, y - self.content_offset()))
    }

    /// Take a fresh status and list, keeping the highlight on the same network.
    fn update_data(
        &mut self,
        status: Status,
        networks: std::result::Result<Vec<Wifi>, Unavailable>,
    ) {
        let focused = self.focused().map(|network| network.name.clone());
        self.status = status;
        self.networks = networks;
        self.focus = focused.and_then(|name| {
            self.networks
                .as_ref()
                .ok()?
                .iter()
                .position(|network| network.name == name)
        });
        self.scroll.target = math::clamp_scroll(self.scroll.target, self.max_scroll());

        if let Some(pending) = &mut self.pending {
            let connected = self
                .networks
                .as_ref()
                .is_ok_and(|list| list.iter().any(|n| n.connected && n.name == pending.name));
            if connected {
                self.pending = None;
            } else if pending.since.elapsed() >= CONNECT_TIMEOUT {
                pending.failed = true;
            }
        }
    }

    fn focused(&self) -> Option<&Wifi> {
        self.networks.as_ref().ok()?.get(self.focus?)
    }

    fn step(&mut self) -> (bool, bool, (i32, i32, i32, i32)) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        self.open.update(dt);
        self.scroll.update(dt);
        if !self.keyboard_mode {
            self.focus = self.row_under_mouse();
        }
        let glow = if self.button_under_mouse() { 1.0 } else { 0.0 };
        let fading = approach(&mut self.button_glow, glow, 16.0, dt);

        let destroy = self.closing && self.open.value <= 0.01;
        let keep_going =
            self.closing || fading || !self.open.settled(0.002) || !self.scroll.settled(0.3);
        let h = self.window_height().round() as i32;
        let y = match self.edge {
            Edge::Top => self.anchor_y,
            Edge::Bottom => self.anchor_y - h,
        };
        let window = (self.anchor_x, y, self.width.round() as i32, h);
        (keep_going, destroy, window)
    }

    unsafe fn paint(&mut self, hwnd: HWND) {
        if self.client_w < 1.0 || self.client_h < 1.0 {
            return;
        }
        let offset = self.content_offset();
        let scene = render_network::Scene {
            scale: self.scale,
            width: self.width,
            full_h: self.full_h,
            offset,
            edge: self.edge,
            status: &self.status,
            networks: &self.networks,
            scroll: self.scroll.value,
            focus: self.focus,
            pending: self.pending.as_ref().map(|p| (p.name.as_str(), p.failed)),
            button_glow: self.button_glow,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let master = ease_out_cubic(self.open.value);
        let result = self
            .gfx
            .frame(hwnd, width, height, master, self.scale, |canvas| unsafe {
                render_network::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("network flyout draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Flyout>> = const { RefCell::new(None) };
    /// The flyout's window handle, kept outside `STATE` so it can be used without a borrow.
    static FLYOUT_HWND: Cell<isize> = const { Cell::new(0) };
}

fn with_state<R>(f: impl FnOnce(&mut Flyout) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

fn current_hwnd() -> Option<HWND> {
    let raw = FLYOUT_HWND.with(|cell| cell.get());
    (raw != 0).then_some(HWND(raw as *mut std::ffi::c_void))
}

/// Is the flyout on screen (including while it slides away)?
pub fn is_open() -> bool {
    current_hwnd().is_some()
}

// ---------------------------------------------------------------------------------------------
// Public entry points (called by the bar)
// ---------------------------------------------------------------------------------------------

/// Open the flyout if it is closed (or closing), close it if it is open. `chip_right` is the
/// right edge of the bar's network chip in bar client pixels; the flyout lines up with it.
pub unsafe fn toggle(bar: HWND, edge: Edge, chip_right: f32) {
    match with_state(|flyout| flyout.closing) {
        Some(false) => close(),
        _ => {
            destroy();
            if let Err(error) = try_open(bar, edge, chip_right) {
                log(&format!("network flyout failed to open: {error}"));
            }
        }
    }
}

/// Start the close animation if the flyout is open. Safe to call at any time.
pub fn close() {
    let existed = with_state(|flyout| {
        flyout.closing = true;
        flyout.open.target = 0.0;
    });
    if existed.is_some() {
        if let Some(hwnd) = current_hwnd() {
            unsafe { request_frame(hwnd) };
        }
    }
}

/// Remove the flyout at once, without animation.
pub unsafe fn destroy() {
    if let Some(hwnd) = current_hwnd() {
        let _ = DestroyWindow(hwnd);
    }
}

// ---------------------------------------------------------------------------------------------
// Window
// ---------------------------------------------------------------------------------------------

unsafe fn ensure_class(instance: HINSTANCE) -> Result<()> {
    if CLASS_REGISTERED.load(Ordering::Relaxed) {
        return Ok(());
    }
    let class = WNDCLASSW {
        style: CS_DROPSHADOW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        lpszClassName: w!("ShellBarNetwork"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(Error::from_thread());
    }
    CLASS_REGISTERED.store(true, Ordering::Relaxed);
    Ok(())
}

unsafe fn try_open(bar: HWND, edge: Edge, chip_right: f32) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
    ensure_class(instance)?;

    let dpi = GetDpiForWindow(bar).max(96);
    let s = dpi as f32 / 96.0;
    let width = theme::FLYOUT_WIDTH * s;
    let full_h = Areas::height(s);

    let mut bar_rect = RECT::default();
    GetWindowRect(bar, &mut bar_rect)?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
    let right = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        info.rcMonitor.right
    } else {
        bar_rect.right
    };
    let margin = scale(theme::MARGIN_X as i32, dpi);
    let anchor_x = (bar_rect.left + chip_right as i32 - width as i32)
        .min(right - margin - width as i32)
        .max(bar_rect.left);
    let anchor_y = match edge {
        Edge::Top => bar_rect.bottom,
        Edge::Bottom => bar_rect.top,
    };

    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        w!("ShellBarNetwork"),
        w!("ShellBar Network"),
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
    let flyout = Flyout {
        gfx,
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
        status: Status::default(),
        networks: Ok(Vec::new()),
        pending: None,
        scroll: Spring::new(0.0),
        mouse: None,
        focus: None,
        keyboard_mode: false,
        button_glow: 0.0,
        last_frame: Instant::now(),
        frame_timer: false,
        tracking_mouse: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(flyout));
    FLYOUT_HWND.with(|cell| cell.set(hwnd.0 as isize));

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
    // Read after the window is up: the first Wi-Fi call may bring up Windows' location prompt.
    refresh(hwnd);
    network::scan();
    SetTimer(Some(hwnd), POLL_TIMER, POLL_MS, None);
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
            with_state(|flyout| flyout.paint(hwnd));
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|flyout| {
                flyout.client_w = width as f32;
                flyout.client_h = height as f32;
                flyout.gfx.resize(width, height);
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                FRAME_TIMER => on_frame(hwnd),
                POLL_TIMER => refresh(hwnd),
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            on_mouse_move(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_state(|flyout| {
                flyout.tracking_mouse = false;
                flyout.mouse = None;
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            with_state(|flyout| {
                let step = f32::from(delta) / 120.0 * 2.0 * flyout.row_h();
                flyout.scroll.target =
                    math::clamp_scroll(flyout.scroll.target - step, flyout.max_scroll());
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            on_click(hwnd, lparam);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            on_key(hwnd, wparam.0 as u16);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                close();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            let _ = KillTimer(Some(hwnd), POLL_TIMER);
            FLYOUT_HWND.with(|cell| cell.set(0));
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
    let start_timer = with_state(|flyout| {
        let first = !flyout.frame_timer;
        flyout.frame_timer = true;
        if first {
            flyout.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let Some((keep_going, destroy, (x, y, width, height))) = with_state(|flyout| flyout.step())
    else {
        return;
    };
    if destroy {
        let _ = DestroyWindow(hwnd);
        return;
    }
    // Resizing sends WM_SIZE to us, so no state borrow may be held here.
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    with_state(|flyout| flyout.paint(hwnd));
    if !keep_going {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|flyout| flyout.frame_timer = false);
    }
}

/// Re-read the connection and the networks in range.
unsafe fn refresh(hwnd: HWND) {
    // Both calls leave the process (COM, the WLAN service), so no borrow is held.
    let status = network::status();
    let networks = network::wifi_list();
    with_state(|flyout| flyout.update_data(status, networks));
    request_frame(hwnd);
}

/// Client coordinates are two signed 16-bit values packed into LPARAM.
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

unsafe fn on_mouse_move(hwnd: HWND, lparam: LPARAM) {
    let position = mouse_position(lparam);
    let start_tracking = with_state(|flyout| {
        if flyout.mouse != Some(position) {
            flyout.keyboard_mode = false;
        }
        flyout.mouse = Some(position);
        let first = !flyout.tracking_mouse;
        flyout.tracking_mouse = true;
        first
    })
    .unwrap_or(false);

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

unsafe fn on_click(hwnd: HWND, lparam: LPARAM) {
    let Some((button, network, closing, needs_location)) = with_state(|flyout| {
        flyout.mouse = Some(mouse_position(lparam));
        flyout.keyboard_mode = false;
        let network = flyout
            .row_under_mouse()
            .and_then(|row| flyout.networks.as_ref().ok()?.get(row).cloned());
        (
            flyout.button_under_mouse(),
            network,
            flyout.closing,
            flyout.networks == Err(Unavailable::NeedsLocation),
        )
    }) else {
        return;
    };
    if closing {
        return;
    }
    if button {
        open_settings(if needs_location {
            w!("ms-settings:privacy-location")
        } else {
            w!("ms-settings:network")
        });
        close();
    } else if let Some(network) = network {
        pick(hwnd, &network);
    }
}

/// Connect to a saved network, or hand a new one to the Windows settings.
unsafe fn pick(hwnd: HWND, network: &Wifi) {
    match network_logic::choose(network) {
        Choice::Connect(profile) => {
            let accepted = network::connect(&profile);
            if !accepted {
                log("network: Windows refused the connection request");
            }
            with_state(|flyout| {
                flyout.pending = Some(Pending {
                    name: network.name.clone(),
                    since: Instant::now(),
                    failed: !accepted,
                });
            });
            request_frame(hwnd);
        }
        Choice::Settings => {
            open_settings(w!("ms-settings:network-wifi"));
            close();
        }
        Choice::Nothing => {}
    }
}

/// Esc closes, Up/Down move, Enter picks.
unsafe fn on_key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE.0 {
        close();
    } else if key == VK_UP.0 || key == VK_DOWN.0 {
        with_state(|flyout| {
            let count = flyout.count();
            if count == 0 {
                return;
            }
            flyout.keyboard_mode = true;
            let next = match flyout.focus {
                Some(row) if key == VK_DOWN.0 => (row + 1).min(count - 1),
                Some(row) => row.saturating_sub(1),
                None => 0,
            };
            flyout.focus = Some(next);
            let view = flyout.areas().list.h();
            let target = math::scroll_to_reveal(next, flyout.row_h(), flyout.scroll.target, view);
            flyout.scroll.target = math::clamp_scroll(target, flyout.max_scroll());
        });
        request_frame(hwnd);
    } else if key == VK_RETURN.0 {
        if let Some(network) = with_state(|flyout| flyout.focused().cloned()).flatten() {
            pick(hwnd, &network);
        }
    }
}

unsafe fn open_settings(page: PCWSTR) {
    let result = ShellExecuteW(
        None,
        w!("open"),
        page,
        PCWSTR::null(),
        PCWSTR::null(),
        SW_SHOWNORMAL,
    );
    // Values of 32 or less are errors.
    if result.0 as isize <= 32 {
        log("could not open the settings page");
    }
}
