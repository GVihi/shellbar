//! The calendar flyout: its window, animation and input. How it looks is in `render_calendar.rs`,
//! the dates themselves in `calendar_logic.rs`.
//!
//! It works like the other popups (`volume_flyout.rs`, `network_flyout.rs`): its own window, `Gfx`
//! and thread-local state, sliding out from the bar's edge, never holding the state borrow across a
//! Win32 call that can dispatch messages. It closes on Esc, on losing activation and on a click
//! elsewhere on the bar.
//!
//! **Input:** the arrow buttons, the mouse wheel, Left / Right or PageUp / PageDown step months,
//! Up / Down step years, TODAY (or Home) jumps back to the current month, and a click on a day of
//! a neighbouring month moves there. While open it re-reads the date every few seconds so the
//! highlighted day follows midnight.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_HOME, VK_LEFT, VK_NEXT,
    VK_PRIOR, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, CS_DROPSHADOW, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNORMAL, WA_INACTIVE, WM_ACTIVATE, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::calendar_logic::{self, Date, Month};
use crate::gfx::Gfx;
use crate::menu_math::{content_offset, reveal_height};
use crate::render_calendar::{self, Controls};
use crate::theme;
use crate::util::{log, scale};

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const POLL_TIMER: usize = 2;
const FRAME_MS: u32 = 16;
const POLL_MS: u32 = 5000;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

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
    /// 0 = closed, 1 = fully open.
    open: Spring,
    closing: bool,

    today: Date,
    month: Month,
    /// 0..1, restarted at every month change so the grid fades and glides in.
    grid_fade: f32,
    grid_dir: f32,
    /// Wheel movement not yet worth a month (touchpads send fractions of a notch).
    wheel: f32,

    mouse: Option<(f32, f32)>,
    prev_glow: f32,
    next_glow: f32,
    today_glow: f32,
    settings_glow: f32,
    glow_cell: Option<usize>,
    cell_glow: f32,

    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

/// What the pointer is over.
#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Prev,
    Next,
    Today,
    Settings,
    Day(usize),
    Nothing,
}

impl Flyout {
    fn window_height(&self) -> f32 {
        reveal_height(self.full_h, self.open.value).max(1.0)
    }

    fn content_offset(&self) -> f32 {
        content_offset(self.full_h, self.window_height(), self.edge == Edge::Top)
    }

    fn controls(&self) -> Controls {
        Controls::compute(self.width, self.scale)
    }

    fn hit(&self) -> Hit {
        let Some((x, y)) = self.mouse else {
            return Hit::Nothing;
        };
        let y = y - self.content_offset();
        let controls = self.controls();
        if controls.prev.contains(x, y) {
            Hit::Prev
        } else if controls.next.contains(x, y) {
            Hit::Next
        } else if controls.today.contains(x, y) {
            Hit::Today
        } else if controls.settings.contains(x, y) {
            Hit::Settings
        } else if let Some(index) = calendar_logic::cell_at(
            x,
            y,
            controls.grid.l,
            controls.grid.t,
            controls.cell_w(),
            controls.cell_h(),
        ) {
            Hit::Day(index)
        } else {
            Hit::Nothing
        }
    }

    fn step(&mut self) -> (bool, bool, (i32, i32, i32, i32)) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        self.open.update(dt);

        let hit = self.hit();
        let glow = |on: bool| if on { 1.0 } else { 0.0 };
        let mut moving = approach(&mut self.prev_glow, glow(hit == Hit::Prev), 16.0, dt);
        moving |= approach(&mut self.next_glow, glow(hit == Hit::Next), 16.0, dt);
        moving |= approach(&mut self.today_glow, glow(hit == Hit::Today), 16.0, dt);
        moving |= approach(
            &mut self.settings_glow,
            glow(hit == Hit::Settings),
            16.0,
            dt,
        );

        // The hovered day lights up; when the pointer moves to another day the new one starts dark.
        let over = match hit {
            Hit::Day(index) => Some(index),
            _ => None,
        };
        if over.is_some() && over != self.glow_cell {
            self.glow_cell = over;
            self.cell_glow = 0.0;
        }
        moving |= approach(&mut self.cell_glow, glow(over.is_some()), 18.0, dt);
        moving |= approach(&mut self.grid_fade, 1.0, 12.0, dt);

        let destroy = self.closing && self.open.value <= 0.01;
        let keep_going = self.closing || moving || !self.open.settled(0.002);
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
        let scene = render_calendar::Scene {
            scale: self.scale,
            width: self.width,
            full_h: self.full_h,
            offset: self.content_offset(),
            edge: self.edge,
            month: self.month,
            today: self.today,
            grid_fade: self.grid_fade,
            grid_dir: self.grid_dir,
            prev_glow: self.prev_glow,
            next_glow: self.next_glow,
            today_glow: self.today_glow,
            settings_glow: self.settings_glow,
            glow_cell: self.glow_cell,
            cell_glow: self.cell_glow,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let master = ease_out_cubic(self.open.value);
        let result = self
            .gfx
            .frame(hwnd, width, height, master, self.scale, |canvas| unsafe {
                render_calendar::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("calendar flyout draw failed: {error}"));
            }
        }
    }

    /// Show another month; the grid glides in from the side the month lies on.
    fn show_month(&mut self, month: Month) {
        if month == self.month {
            return;
        }
        let forward = (month.year, month.month) > (self.month.year, self.month.month);
        self.month = month;
        self.grid_fade = 0.0;
        self.grid_dir = if forward { 1.0 } else { -1.0 };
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

/// Today's date from the system clock.
fn today() -> Date {
    let now = unsafe { GetLocalTime() };
    Date {
        year: i32::from(now.wYear),
        month: u32::from(now.wMonth),
        day: u32::from(now.wDay),
    }
}

// ---------------------------------------------------------------------------------------------
// Public entry points (called by the bar)
// ---------------------------------------------------------------------------------------------

/// Open the flyout if it is closed (or closing), close it if it is open. `chip_right` is the
/// right edge of the bar's clock in bar client pixels; the flyout lines up with it.
pub unsafe fn toggle(bar: HWND, edge: Edge, chip_right: f32) {
    match with_state(|flyout| flyout.closing) {
        Some(false) => close(),
        _ => {
            destroy();
            if let Err(error) = try_open(bar, edge, chip_right) {
                log(&format!("calendar flyout failed to open: {error}"));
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
        lpszClassName: w!("ShellBarCalendar"),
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
    let full_h = theme::CALENDAR_HEIGHT * s;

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
        w!("ShellBarCalendar"),
        w!("ShellBar Calendar"),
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

    let date = today();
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
        today: date,
        month: Month::of(date),
        grid_fade: 1.0,
        grid_dir: 1.0,
        wheel: 0.0,
        mouse: None,
        prev_glow: 0.0,
        next_glow: 0.0,
        today_glow: 0.0,
        settings_glow: 0.0,
        glow_cell: None,
        cell_glow: 0.0,
        last_frame: Instant::now(),
        frame_timer: false,
        tracking_mouse: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(flyout));
    FLYOUT_HWND.with(|cell| cell.set(hwnd.0 as isize));

    // Shown one pixel tall; the first frame grows it. Activated so Esc and click-away work.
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
                POLL_TIMER => poll(hwnd),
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
        WM_LBUTTONDOWN => {
            on_button_down(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The wheel delta is the high word of WPARAM, signed, in multiples of 120.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            on_wheel(hwnd, f32::from(delta) / 120.0);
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

/// Follow the system clock, so the lit day moves on at midnight while the flyout is open.
unsafe fn poll(hwnd: HWND) {
    let date = today();
    let changed = with_state(|flyout| {
        let changed = flyout.today != date;
        flyout.today = date;
        changed
    })
    .unwrap_or(false);
    if changed {
        request_frame(hwnd);
    }
}

/// Client coordinates are two signed 16-bit values packed into LPARAM.
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

unsafe fn on_mouse_move(hwnd: HWND, lparam: LPARAM) {
    let start_tracking = with_state(|flyout| {
        flyout.mouse = Some(mouse_position(lparam));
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

unsafe fn on_button_down(hwnd: HWND, lparam: LPARAM) {
    let Some((hit, closing)) = with_state(|flyout| {
        flyout.mouse = Some(mouse_position(lparam));
        (flyout.hit(), flyout.closing)
    }) else {
        return;
    };
    if closing {
        return;
    }
    match hit {
        Hit::Prev => shift_months(hwnd, -1),
        Hit::Next => shift_months(hwnd, 1),
        Hit::Today => go_to_today(hwnd),
        Hit::Settings => {
            open_date_settings();
            close();
        }
        Hit::Day(index) => {
            // A grey day of a neighbouring month: go there.
            with_state(|flyout| {
                let cell = calendar_logic::grid(flyout.month)[index];
                if !cell.in_month {
                    flyout.show_month(Month::of(cell.date));
                }
            });
        }
        Hit::Nothing => {}
    }
    request_frame(hwnd);
}

/// The wheel steps months: up (away from you) goes back in time, like scrolling a list.
unsafe fn on_wheel(hwnd: HWND, notches: f32) {
    let months = with_state(|flyout| {
        flyout.wheel -= notches;
        let whole = flyout.wheel.trunc();
        flyout.wheel -= whole;
        whole as i32
    })
    .unwrap_or(0);
    if months != 0 {
        shift_months(hwnd, months);
    }
}

/// Esc closes, Left / Right and PageUp / PageDown step months, Up / Down step years, Home or T
/// jumps back to today.
unsafe fn on_key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE.0 {
        close();
    } else if key == VK_LEFT.0 || key == VK_PRIOR.0 {
        shift_months(hwnd, -1);
    } else if key == VK_RIGHT.0 || key == VK_NEXT.0 {
        shift_months(hwnd, 1);
    } else if key == VK_UP.0 {
        shift_months(hwnd, -12);
    } else if key == VK_DOWN.0 {
        shift_months(hwnd, 12);
    } else if key == VK_HOME.0 || key == u16::from(b'T') {
        go_to_today(hwnd);
    }
}

unsafe fn shift_months(hwnd: HWND, months: i32) {
    with_state(|flyout| {
        let month = flyout.month.shifted(months);
        flyout.show_month(month);
    });
    request_frame(hwnd);
}

unsafe fn go_to_today(hwnd: HWND) {
    with_state(|flyout| {
        let month = Month::of(flyout.today);
        flyout.show_month(month);
    });
    request_frame(hwnd);
}

unsafe fn open_date_settings() {
    let result = ShellExecuteW(
        None,
        w!("open"),
        w!("ms-settings:dateandtime"),
        PCWSTR::null(),
        PCWSTR::null(),
        SW_SHOWNORMAL,
    );
    // Values of 32 or less are errors.
    if result.0 as isize <= 32 {
        log("could not open the date and time settings");
    }
}
