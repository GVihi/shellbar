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
//! **Search and keys:** typing filters the list (fuzzy, see `fuzzy.rs`), Up/Down move the
//! highlight, Enter launches it, Esc clears the search and then closes. Right-click a row (or
//! Ctrl+P on the highlighted one) pins/unpins it. Pins and recently launched apps are kept in
//! `usage.rs`'s file; which rows to show is decided by `menu_list.rs`.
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
    GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_DOWN, VK_ESCAPE,
    VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadCursorW,
    RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, CS_DROPSHADOW, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_DESTROY,
    WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP,
    WM_SIZE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::apps::{self, App};
use crate::gfx::Gfx;
use crate::menu_list::{self, Row};
use crate::menu_math as math;
use crate::power;
use crate::power_logic::{self, Confirm};
use crate::render_menu;
use crate::theme;
use crate::usage::Usage;
use crate::util::{log, scale};

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 16;
/// The app list is re-read from Windows when it is older than this, so newly installed apps
/// show up without restarting the bar.
const APPS_MAX_AGE: Duration = Duration::from_secs(300);
/// Rows scrolled per mouse-wheel notch.
const WHEEL_ROWS: f32 = 3.0;
/// The search box stops accepting letters after this many characters.
const MAX_QUERY: usize = 40;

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

/// Look apps up by id in the (cached) app list, keeping the order of `ids`. Ids that are no
/// longer installed are left out.
pub fn apps_by_id(ids: &[String]) -> Vec<App> {
    let all = cached_apps();
    ids.iter()
        .filter_map(|id| all.iter().find(|app| &app.id == id).cloned())
        .collect()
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
    /// Every app, sorted. `rows` is derived from it, `usage` and `query`.
    all: Vec<App>,
    rows: Vec<Row>,
    /// How many of `rows` are apps (not headings); shown in the header.
    app_count: usize,
    query: String,
    usage: Usage,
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
    /// The highlighted row: under the pointer, or moved with the arrow keys. Always an app row.
    focus: Option<usize>,
    /// True after a key press, false after the pointer moves. While true the pointer does not
    /// steal the highlight (a still mouse resting over the list must not undo arrow-key moves).
    keyboard_mode: bool,
    /// The power buttons in the footer: which one waits for a confirming click, and how lit
    /// each is (0 = idle, 1 = pointer over it).
    power: Confirm,
    power_glow: [f32; power_logic::COUNT],
    /// The highlight bar follows the focused row with a spring (in list pixels, scroll excluded).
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

    /// Everything below the list: separator and power buttons.
    fn footer_h(&self) -> f32 {
        theme::POPUP_FOOTER * self.scale
    }

    fn view_h(&self) -> f32 {
        math::view_height(self.full_h, self.list_top(), self.footer_h())
    }

    /// Rectangle of power button `index` in content coordinates (before the slide-in offset).
    fn button_rect(&self, index: usize) -> (f32, f32, f32, f32) {
        let s = self.scale;
        math::footer_button(
            index,
            power_logic::COUNT,
            self.pad(),
            self.width - self.pad(),
            self.list_top() + self.view_h() + 10.0 * s,
            theme::POPUP_BUTTON_H * s,
            theme::POPUP_BUTTON_GAP * s,
        )
    }

    fn button_under_mouse(&self) -> Option<usize> {
        let (x, y) = self.mouse?;
        let s = self.scale;
        math::footer_button_at(
            x,
            y - self.content_offset(),
            power_logic::COUNT,
            self.pad(),
            self.width - self.pad(),
            self.list_top() + self.view_h() + 10.0 * s,
            theme::POPUP_BUTTON_H * s,
            theme::POPUP_BUTTON_GAP * s,
        )
    }

    fn max_scroll(&self) -> f32 {
        math::max_scroll(self.rows.len(), self.row_h(), self.view_h())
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
        let index = math::row_at(list_y, self.scroll.value, self.row_h(), self.rows.len())?;
        // Headings can't be hovered or clicked.
        self.rows[index].app().map(|_| index)
    }

    /// Move the highlight. The first time it appears it starts on its row instead of flying in
    /// from wherever it was last.
    fn set_focus(&mut self, new: Option<usize>) {
        if self.focus.is_none() {
            if let Some(row) = new {
                self.highlight_y.snap(row as f32 * self.row_h());
            }
        }
        self.focus = new;
    }

    /// Scroll the focused row into view, together with its heading when it is the first of a section.
    fn reveal_focus(&mut self) {
        let Some(index) = self.focus else {
            return;
        };
        let row_h = self.row_h();
        let mut target = math::scroll_to_reveal(index, row_h, self.scroll.target, self.view_h());
        if index > 0 && matches!(self.rows[index - 1], Row::Section(_)) {
            target = target.min((index - 1) as f32 * row_h);
        }
        self.scroll.target = math::clamp_scroll(target, self.max_scroll());
    }

    /// Rebuild the rows after the query or the pins changed. `keep` is an app whose highlight
    /// should follow it to its new row; otherwise, with the keyboard in use, the best (first)
    /// match is highlighted so Enter launches it.
    fn refresh_rows(&mut self, keep: Option<&str>, reset_scroll: bool) {
        self.rows = menu_list::build(&self.all, &self.usage, &self.query);
        self.app_count = self.rows.iter().filter(|row| row.app().is_some()).count();

        let kept = keep.and_then(|id| {
            self.rows
                .iter()
                .position(|row| row.app().is_some_and(|app| app.id == id))
        });
        let focus = match kept {
            Some(index) => Some(index),
            None if self.keyboard_mode => menu_list::first_selectable(&self.rows),
            None => None,
        };
        self.set_focus(focus);

        if reset_scroll {
            self.scroll.target = 0.0;
            self.scroll.snap(0.0);
        } else {
            self.scroll.target = math::clamp_scroll(self.scroll.target, self.max_scroll());
        }
        self.reveal_focus();
    }

    /// Advance animations by the real time since the last frame.
    fn step(&mut self) -> Step {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;

        self.open.update(dt);
        self.scroll.target = math::clamp_scroll(self.scroll.target, self.max_scroll());
        self.scroll.update(dt);

        // With the pointer in charge, the highlight is whatever row it is over (also while the
        // list scrolls underneath it). Keyboard moves are applied where the key arrives.
        if !self.keyboard_mode {
            let hovered = self.row_under_mouse();
            self.set_focus(hovered);
        }
        if let Some(row) = self.focus {
            self.highlight_y.target = row as f32 * self.row_h();
        }
        self.highlight_y.update(dt);
        let alpha_target = if self.focus.is_some() { 1.0 } else { 0.0 };
        let mut fading = approach(&mut self.highlight_alpha, alpha_target, 18.0, dt);

        // Power buttons light up under the pointer; an armed one gives up after a few seconds.
        let hovered_button = self.button_under_mouse();
        for index in 0..power_logic::COUNT {
            let target = if hovered_button == Some(index) {
                1.0
            } else {
                0.0
            };
            fading |= approach(&mut self.power_glow[index], target, 16.0, dt);
        }
        self.power.tick(dt);

        let destroy = self.closing && self.open.value <= 0.01;
        let animating = !self.open.settled(0.002)
            || !self.scroll.settled(0.3)
            || !self.highlight_y.settled(0.3)
            || fading
            || self.power.armed().is_some();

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
            rows: &self.rows,
            app_count: self.app_count,
            query: &self.query,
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
            focus: self.focus,
            buttons: std::array::from_fn(|index| self.button_rect(index)),
            power_glow: self.power_glow,
            power_armed: self.power.armed(),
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

/// Is the popup on screen (including while it slides away)?
pub fn is_open() -> bool {
    current_hwnd().is_some()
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

    let all = cached_apps();
    let usage = Usage::load();
    let rows = menu_list::build(&all, &usage, "");
    let app_count = rows.iter().filter(|row| row.app().is_some()).count();
    let pad = theme::POPUP_PAD * s;
    let max_h = (theme::POPUP_MAX_HEIGHT * s).min(work_h - 2.0 * pad);
    // Sized once from the unfiltered list (headings included) and kept while the user types, so
    // the window doesn't change size under their hands.
    let full_h = math::popup_height(
        rows.len(),
        theme::POPUP_ROW * s,
        theme::POPUP_HEADER * s,
        theme::POPUP_FOOTER * s,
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
        all,
        rows,
        app_count,
        query: String::new(),
        usage,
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
        focus: None,
        keyboard_mode: false,
        power: Confirm::default(),
        power_glow: [0.0; power_logic::COUNT],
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
            let icons_pending = with_state(|popup| {
                popup.paint(hwnd);
                popup.gfx.app_icons_pending()
            })
            .unwrap_or(false);
            let _ = ValidateRect(Some(hwnd), None);
            if icons_pending {
                request_frame(hwnd);
            }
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
        WM_RBUTTONUP => {
            on_right_click(hwnd, lparam);
            LRESULT(0)
        }
        WM_CHAR => {
            on_char(hwnd, wparam.0 as u32);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            on_key(hwnd, wparam.0 as u16);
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
    // Icons are fetched a few per frame; while some are still waiting, keep the timer running so
    // the list fills in even though nothing else is animating.
    let icons_pending = with_state(|popup| {
        popup.paint(hwnd);
        popup.gfx.app_icons_pending()
    })
    .unwrap_or(false);

    if !step.keep_going && !icons_pending {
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
        // A real pointer move (Windows also sends one when a window appears under a still mouse;
        // that one has the same position) hands the highlight back to the pointer.
        if popup.mouse != Some(position) {
            popup.keyboard_mode = false;
        }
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

/// What a left click landed on.
enum Hit {
    Power(usize),
    App(App),
    Nothing,
}

unsafe fn on_click(hwnd: HWND) {
    // Work out what was clicked, then drop the borrow before launching anything.
    let hit = with_state(|popup| {
        popup.keyboard_mode = false;
        if let Some(index) = popup.button_under_mouse() {
            return Hit::Power(index);
        }
        // Any click away from the armed button calls the confirmation off.
        popup.power.cancel();
        match popup
            .row_under_mouse()
            .and_then(|row| popup.rows[row].app().cloned())
        {
            Some(app) => Hit::App(app),
            None => Hit::Nothing,
        }
    });
    match hit {
        Some(Hit::Power(index)) => press_power(hwnd, index),
        Some(Hit::App(app)) => launch_chosen(hwnd, Some(app)),
        Some(Hit::Nothing) | None => request_frame(hwnd),
    }
}

/// A power button was clicked: arm it, or (second click / harmless action) run it.
unsafe fn press_power(hwnd: HWND, index: usize) {
    let action = with_state(|popup| popup.power.press(index)).flatten();
    if let Some(action) = action {
        if let Err(message) = power::run(action) {
            log(&format!("start menu: {message}"));
        }
        begin_close();
    }
    request_frame(hwnd);
}

/// Launch `chosen` (if any): remember it as recent, start it, close the popup.
unsafe fn launch_chosen(hwnd: HWND, chosen: Option<App>) {
    let Some(app) = chosen else {
        return;
    };

    let usage = with_state(|popup| {
        popup.usage.record_launch(&app.id);
        popup.usage.clone()
    });
    if let Some(usage) = usage {
        usage.save();
    }

    if let Err(message) = apps::launch(&app) {
        log(&format!("start menu: {message}"));
    }
    begin_close();
    request_frame(hwnd);
}

/// Right click on a row pins or unpins that app.
unsafe fn on_right_click(hwnd: HWND, lparam: LPARAM) {
    let position = mouse_position(lparam);
    let row = with_state(|popup| {
        popup.mouse = Some(position);
        popup.keyboard_mode = false;
        popup.row_under_mouse()
    })
    .flatten();
    toggle_pin(hwnd, row);
}

/// Pin or unpin the app on `row` (an index into the current rows), then save.
unsafe fn toggle_pin(hwnd: HWND, row: Option<usize>) {
    let Some(row) = row else {
        return;
    };
    let usage = with_state(|popup| {
        let id = popup.rows.get(row)?.app()?.id.clone();
        popup.usage.toggle_pin(&id);
        // The highlight follows the app to wherever the pin moved it (into or out of PINNED).
        popup.refresh_rows(Some(&id), false);
        Some(popup.usage.clone())
    })
    .flatten();
    if let Some(usage) = usage {
        usage.save();
    }
    request_frame(hwnd);
}

/// A character typed (WM_CHAR delivers UTF-16 units; lone surrogates, i.e. emoji, are ignored).
unsafe fn on_char(hwnd: HWND, code: u32) {
    let changed = with_state(|popup| {
        let changed = match code {
            0x08 => popup.query.pop().is_some(),
            // Printable characters; the C0 controls (Enter, Tab, Ctrl+letters) and DEL are not text.
            0x20.. if code != 0x7F => match char::from_u32(code) {
                Some(ch) if popup.query.chars().count() < MAX_QUERY => {
                    popup.query.push(ch);
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if changed {
            popup.keyboard_mode = true;
            popup.refresh_rows(None, true);
        }
        changed
    })
    .unwrap_or(false);
    if changed {
        request_frame(hwnd);
    }
}

/// Special keys: Esc, Up, Down, Enter, Ctrl+P.
unsafe fn on_key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE.0 {
        // An armed power button is called off first, before the search is touched.
        let disarmed = with_state(|popup| popup.power.cancel()).unwrap_or(false);
        if disarmed {
            request_frame(hwnd);
            return;
        }
        // First Esc clears the search, a second one closes the menu.
        let cleared = with_state(|popup| {
            if popup.query.is_empty() {
                return false;
            }
            popup.query.clear();
            popup.keyboard_mode = true;
            popup.refresh_rows(None, true);
            true
        })
        .unwrap_or(false);
        if !cleared {
            begin_close();
        }
        request_frame(hwnd);
    } else if key == VK_UP.0 || key == VK_DOWN.0 {
        let delta = if key == VK_DOWN.0 { 1 } else { -1 };
        with_state(|popup| {
            popup.keyboard_mode = true;
            let next = menu_list::step_selection(&popup.rows, popup.focus, delta);
            popup.set_focus(next);
            popup.reveal_focus();
        });
        request_frame(hwnd);
    } else if key == VK_RETURN.0 {
        let chosen = with_state(|popup| {
            popup
                .focus
                .and_then(|row| popup.rows.get(row))
                .and_then(|row| row.app())
                .cloned()
        })
        .flatten();
        launch_chosen(hwnd, chosen);
    } else if key == u16::from(b'P') {
        // High bit of GetKeyState = the key is down.
        let ctrl_down = (GetKeyState(i32::from(VK_CONTROL.0)) as u16 & 0x8000) != 0;
        if ctrl_down {
            let focus = with_state(|popup| popup.focus).flatten();
            toggle_pin(hwnd, focus);
        }
    }
}
