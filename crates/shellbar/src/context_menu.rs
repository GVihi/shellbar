//! The bar's right-click menu: its window, animation and input. How it looks is in
//! `render_context.rs`, the layout maths and the list of items in `context_math.rs`.
//!
//! It works like the start menu popup (`startmenu.rs`): a second window on the bar's UI thread
//! with its own `Gfx` and thread-local state, sliding out from the bar's edge, and never holding
//! the state borrow across a Win32 call that can dispatch messages. It closes on Esc, on losing
//! activation, on any click on the bar and after an item is picked.
//!
//! The menu doesn't carry out anything itself: it posts `WM_MENU_COMMAND` to the bar.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, KillTimer,
    LoadCursorW, PostMessageW, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos,
    CS_DROPSHADOW, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, WA_INACTIVE,
    WM_ACTIVATE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
    WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::context_math::{self as math, MenuCommand};
use crate::gfx::Gfx;
use crate::menu_math::{content_offset, reveal_height};
use crate::render_context;
use crate::theme;
use crate::util::log;

/// Posted to the bar when an item is picked; WPARAM is `MenuCommand::index`.
pub const WM_MENU_COMMAND: u32 = WM_USER + 3;

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 16;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

struct Menu {
    gfx: Gfx,
    /// The bar, which receives the picked command.
    bar: HWND,
    edge: Edge,
    scale: f32,
    /// Left edge on screen, and where the menu touches the bar (its top below a top bar, its
    /// bottom above a bottom bar).
    anchor_x: i32,
    anchor_y: i32,
    width: f32,
    full_h: f32,
    client_w: f32,
    client_h: f32,
    /// 0 = closed, 1 = fully open.
    open: Spring,
    closing: bool,
    /// Last mouse position in client pixels; `None` when the pointer is outside.
    mouse: Option<(f32, f32)>,
    focus: Option<usize>,
    /// True after a key press: the pointer must move before it takes the highlight back.
    keyboard_mode: bool,
    highlight_y: Spring,
    highlight_alpha: f32,
    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

impl Menu {
    fn pad(&self) -> f32 {
        theme::CONTEXT_PAD * self.scale
    }

    fn row_h(&self) -> f32 {
        theme::CONTEXT_ROW * self.scale
    }

    fn sep_h(&self) -> f32 {
        theme::CONTEXT_SEPARATOR * self.scale
    }

    fn window_height(&self) -> f32 {
        reveal_height(self.full_h, self.open.value).max(1.0)
    }

    fn content_offset(&self) -> f32 {
        content_offset(self.full_h, self.window_height(), self.edge == Edge::Top)
    }

    fn item_under_mouse(&self) -> Option<usize> {
        let (x, y) = self.mouse?;
        if x < self.pad() || x >= self.width - self.pad() {
            return None;
        }
        math::item_at(
            y - self.content_offset(),
            self.pad(),
            self.row_h(),
            self.sep_h(),
        )
    }

    /// Move the highlight. When it first appears it starts on its item instead of flying in.
    fn set_focus(&mut self, new: Option<usize>) {
        if let Some(index) = new {
            let y = math::item_top(index, self.pad(), self.row_h(), self.sep_h());
            if self.focus.is_none() {
                self.highlight_y.snap(y);
            }
            self.highlight_y.target = y;
            self.focus = new;
        } else {
            self.focus = None;
        }
    }

    /// Advance the animations. Returns `(keep_going, destroy, window rectangle)`.
    fn step(&mut self) -> (bool, bool, (i32, i32, i32, i32)) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;

        self.open.update(dt);
        // A closing menu keeps the picked item lit while it slides away.
        if !self.keyboard_mode && !self.closing {
            let hovered = self.item_under_mouse();
            self.set_focus(hovered);
        }
        self.highlight_y.update(dt);
        let alpha = if self.focus.is_some() { 1.0 } else { 0.0 };
        let fading = approach(&mut self.highlight_alpha, alpha, 18.0, dt);

        let destroy = self.closing && self.open.value <= 0.01;
        let keep_going =
            self.closing || fading || !self.open.settled(0.002) || !self.highlight_y.settled(0.3);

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
        let scene = render_context::Scene {
            scale: self.scale,
            width: self.width,
            full_h: self.full_h,
            offset: self.content_offset(),
            edge: self.edge,
            pad: self.pad(),
            row_h: self.row_h(),
            sep_h: self.sep_h(),
            focus: self.focus,
            highlight_y: self.highlight_y.value,
            highlight_alpha: self.highlight_alpha,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let master = ease_out_cubic(self.open.value);
        let result = self
            .gfx
            .frame(hwnd, width, height, master, self.scale, |canvas| unsafe {
                render_context::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("context menu draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Menu>> = const { RefCell::new(None) };
    /// The menu's window handle, kept outside `STATE` so it can be used without a borrow.
    static MENU_HWND: Cell<isize> = const { Cell::new(0) };
}

fn with_state<R>(f: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

fn current_hwnd() -> Option<HWND> {
    let raw = MENU_HWND.with(|cell| cell.get());
    (raw != 0).then_some(HWND(raw as *mut std::ffi::c_void))
}

/// Is the menu on screen (including while it slides away)?
pub fn is_open() -> bool {
    current_hwnd().is_some()
}

// ---------------------------------------------------------------------------------------------
// Public entry points (called by the bar)
// ---------------------------------------------------------------------------------------------

/// Open the menu at the pointer's horizontal position. One that is already open moves there.
pub unsafe fn open(bar: HWND, edge: Edge) {
    destroy();
    if let Err(error) = try_open(bar, edge) {
        log(&format!("context menu failed to open: {error}"));
    }
}

/// Start the close animation if the menu is open. Safe to call at any time.
pub fn close() {
    let existed = with_state(|menu| {
        menu.closing = true;
        menu.open.target = 0.0;
    });
    if existed.is_some() {
        if let Some(hwnd) = current_hwnd() {
            unsafe { request_frame(hwnd) };
        }
    }
}

/// Remove the menu at once, without animation.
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
        lpszClassName: w!("ShellBarContextMenu"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(Error::from_thread());
    }
    CLASS_REGISTERED.store(true, Ordering::Relaxed);
    Ok(())
}

unsafe fn try_open(bar: HWND, edge: Edge) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
    ensure_class(instance)?;

    let dpi = GetDpiForWindow(bar).max(96);
    let s = dpi as f32 / 96.0;
    let width = theme::CONTEXT_WIDTH * s;
    let full_h = math::menu_height(
        theme::CONTEXT_PAD * s,
        theme::CONTEXT_ROW * s,
        theme::CONTEXT_SEPARATOR * s,
    );

    let mut cursor = POINT::default();
    GetCursorPos(&mut cursor)?;
    let mut bar_rect = RECT::default();
    GetWindowRect(bar, &mut bar_rect)?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
    let (left, right) = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        (info.rcMonitor.left, info.rcMonitor.right)
    } else {
        (bar_rect.left, bar_rect.right)
    };
    let anchor_x = math::menu_left(cursor.x, width as i32, left, right);
    let anchor_y = match edge {
        Edge::Top => bar_rect.bottom,
        Edge::Bottom => bar_rect.top,
    };

    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        w!("ShellBarContextMenu"),
        w!("ShellBar Menu"),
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
    let menu = Menu {
        gfx,
        bar,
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
        mouse: None,
        focus: None,
        keyboard_mode: false,
        highlight_y: Spring::new(0.0),
        highlight_alpha: 0.0,
        last_frame: Instant::now(),
        frame_timer: false,
        tracking_mouse: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(menu));
    MENU_HWND.with(|cell| cell.set(hwnd.0 as isize));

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
            with_state(|menu| menu.paint(hwnd));
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|menu| {
                menu.client_w = width as f32;
                menu.client_h = height as f32;
                menu.gfx.resize(width, height);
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
            with_state(|menu| {
                menu.tracking_mouse = false;
                menu.mouse = None;
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        // Either button picks, as in a Windows context menu.
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let clicked = with_state(|menu| {
                menu.mouse = Some(mouse_position(lparam));
                menu.keyboard_mode = false;
                menu.item_under_mouse()
            })
            .flatten();
            pick(clicked);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            on_key(hwnd, wparam.0 as u16);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            // Clicked another window or the desktop.
            if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE {
                close();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            MENU_HWND.with(|cell| cell.set(0));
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
    let start_timer = with_state(|menu| {
        let first = !menu.frame_timer;
        menu.frame_timer = true;
        if first {
            menu.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let Some((keep_going, destroy, (x, y, width, height))) = with_state(|menu| menu.step()) else {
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
    with_state(|menu| menu.paint(hwnd));
    if !keep_going {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|menu| menu.frame_timer = false);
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
    let start_tracking = with_state(|menu| {
        if menu.mouse != Some(position) {
            menu.keyboard_mode = false;
        }
        menu.mouse = Some(position);
        let first = !menu.tracking_mouse;
        menu.tracking_mouse = true;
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

/// Send the item's command to the bar and close. A closing menu ignores further picks.
unsafe fn pick(index: Option<usize>) {
    let Some(command) = index.and_then(MenuCommand::from_index) else {
        return;
    };
    let Some(bar) = with_state(|menu| (!menu.closing).then_some(menu.bar)).flatten() else {
        return;
    };
    let _ = PostMessageW(
        Some(bar),
        WM_MENU_COMMAND,
        WPARAM(command.index()),
        LPARAM(0),
    );
    close();
}

/// Esc closes, Up/Down move, Enter picks.
unsafe fn on_key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE.0 {
        close();
    } else if key == VK_UP.0 || key == VK_DOWN.0 {
        let delta = if key == VK_DOWN.0 { 1 } else { -1 };
        with_state(|menu| {
            menu.keyboard_mode = true;
            let next = math::step(menu.focus, delta);
            menu.set_focus(Some(next));
        });
        request_frame(hwnd);
    } else if key == VK_RETURN.0 {
        pick(with_state(|menu| menu.focus).flatten());
    }
}
