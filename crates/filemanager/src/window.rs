//! The file manager's window: a frameless top-level window with our own Neon title bar.
//!
//! It keeps Windows' sizing frame and snapping (the style is `WS_OVERLAPPEDWINDOW`) but answers
//! `WM_NCCALCSIZE` so the whole window is client area, then tells Windows which parts are the
//! drag area and the resize edges (`WM_NCHITTEST`). The three title bar buttons are client area,
//! so they get ordinary mouse messages and hover animation.
//!
//! Like the bar, drawing happens on `WM_PAINT` and from a ~60 fps timer that only runs while
//! something animates (button hovers, the list easing to its scroll target). State lives in a
//! thread-local `RefCell`, and its borrow is never held across a Win32 call that can dispatch
//! messages (resizing, showing, destroying).

use std::cell::RefCell;
use std::time::Instant;

use neon_ui::anim::approach;
use neon_ui::gfx::Gfx;
use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, ScreenToClient, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    IsIconic, IsZoomed, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, MINMAXINFO, MSG, NCCALCSIZE_PARAMS, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW,
};

use crate::chrome_logic::{self, Button, Edge, Hit};
use crate::list_logic::{self, ScrollKey};
use crate::log;
use crate::model::Folder;
use crate::render::{self, Scene};
use crate::theme;

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 16;

struct App {
    gfx: Gfx,
    /// DPI scale factor (1.0 at 96 DPI).
    scale: f32,
    client_w: f32,
    client_h: f32,
    maximized: bool,
    /// Last mouse position in client pixels; `None` when the pointer is outside.
    mouse: Option<(f32, f32)>,
    /// The button the left mouse button went down on; it only fires if released on it too.
    pressed: Option<Button>,
    /// Eased hover amount of each title bar button (0..1).
    hover: [f32; 3],
    /// The folder on show.
    folder: Folder,
    /// How far the list is scrolled (physical pixels), and where it is easing to.
    scroll: f32,
    scroll_target: f32,
    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

impl App {
    fn button_at(&self, position: (f32, f32)) -> Option<Button> {
        chrome_logic::button_at(position.0, position.1, self.client_w, self.scale)
    }

    /// Height of one list row, and of the window the list scrolls in.
    fn row_h(&self) -> f32 {
        chrome_logic::row_height(self.scale)
    }

    fn view_h(&self) -> f32 {
        chrome_logic::list_rect(self.client_w, self.client_h, self.scale).h()
    }

    /// Keep the scroll position valid after the window or the list changed size.
    fn clamp_scroll(&mut self) {
        let (count, row_h, view_h) = (self.folder.entries.len(), self.row_h(), self.view_h());
        self.scroll = list_logic::clamp_scroll(self.scroll, count, row_h, view_h);
        self.scroll_target = list_logic::clamp_scroll(self.scroll_target, count, row_h, view_h);
    }

    /// Advance the hover and scroll animations. Returns true while anything is still moving.
    fn step(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;

        let hovered = self.mouse.and_then(|position| self.button_at(position));
        let mut moving = false;
        for button in Button::ALL {
            let target = if hovered == Some(button) { 1.0 } else { 0.0 };
            if approach(&mut self.hover[button.index()], target, 18.0, dt) {
                moving = true;
            }
        }
        if approach(&mut self.scroll, self.scroll_target, theme::SCROLL_RATE, dt) {
            moving = true;
        }
        moving
    }

    unsafe fn paint(&mut self, hwnd: HWND) {
        if self.client_w < 1.0 || self.client_h < 1.0 {
            return;
        }
        let scene = Scene {
            width: self.client_w,
            height: self.client_h,
            scale: self.scale,
            maximized: self.maximized,
            hover: self.hover,
            folder: &self.folder,
            scroll: self.scroll,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let result = self
            .gfx
            .frame(hwnd, width, height, 1.0, self.scale, |canvas| unsafe {
                render::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

// ---------------------------------------------------------------------------------------------
// Start-up and message loop
// ---------------------------------------------------------------------------------------------

/// Create the window showing `folder` and run until it is closed.
pub unsafe fn run(folder: Folder) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
    let class = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hCursor: LoadCursorW(None, IDC_ARROW)?,
        lpszClassName: w!("NeonFilesWindow"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(Error::from_thread());
    }

    // The window is created sized for the system DPI; if it lands on a monitor with another DPI
    // it is resized right below.
    let system_scale = GetDpiForSystem().max(96) as f32 / 96.0;
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("NeonFilesWindow"),
        w!("Neon Files"),
        WS_OVERLAPPEDWINDOW,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        (theme::START_WIDTH * system_scale) as i32,
        (theme::START_HEIGHT * system_scale) as i32,
        None,
        None,
        Some(instance),
        None,
    )?;

    let dpi = GetDpiForWindow(hwnd).max(96);
    let scale = dpi as f32 / 96.0;
    if (scale - system_scale).abs() > 0.001 {
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            (theme::START_WIDTH * scale) as i32,
            (theme::START_HEIGHT * scale) as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    let mut client = RECT::default();
    if let Err(error) = GetClientRect(hwnd, &mut client) {
        let _ = DestroyWindow(hwnd);
        return Err(error);
    }
    let gfx = match Gfx::new(dpi) {
        Ok(gfx) => gfx,
        Err(error) => {
            // Don't leave an invisible window behind.
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
    };
    let app = App {
        gfx,
        scale,
        client_w: (client.right - client.left) as f32,
        client_h: (client.bottom - client.top) as f32,
        maximized: false,
        mouse: None,
        pressed: None,
        hover: [0.0; 3],
        folder,
        scroll: 0.0,
        scroll_target: 0.0,
        last_frame: Instant::now(),
        frame_timer: false,
        tracking_mouse: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(app));

    let _ = ShowWindow(hwnd, SW_SHOW);

    let mut message = MSG::default();
    while GetMessageW(&mut message, None, 0, 0).0 > 0 {
        let _ = TranslateMessage(&message);
        DispatchMessageW(&message);
    }
    Ok(())
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCCALCSIZE => {
            on_nc_calc_size(hwnd, wparam, lparam);
            LRESULT(0)
        }
        WM_NCHITTEST => on_nc_hit_test(hwnd, lparam),
        WM_GETMINMAXINFO => {
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
            info.ptMinTrackSize.x = (theme::MIN_WIDTH * scale) as i32;
            info.ptMinTrackSize.y = (theme::MIN_HEIGHT * scale) as i32;
            LRESULT(0)
        }
        WM_PAINT => {
            with_state(|app| app.paint(hwnd));
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            let maximized = IsZoomed(hwnd).as_bool();
            with_state(|app| {
                app.client_w = width as f32;
                app.client_h = height as f32;
                app.maximized = maximized;
                // A minimised window reports a zero size; keep the old render target then.
                if width > 0 && height > 0 {
                    app.gfx.resize(width, height);
                }
                // A taller window can show more rows, which may leave the old position past the end.
                app.clamp_scroll();
            });
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            with_state(|app| {
                // Rows change size with the DPI; scale the position so the same row stays on top.
                let new_scale = dpi as f32 / 96.0;
                let ratio = new_scale / app.scale;
                app.scroll *= ratio;
                app.scroll_target *= ratio;
                app.scale = new_scale;
                if let Err(error) = app.gfx.set_dpi(dpi) {
                    log(&format!("font rebuild failed: {error}"));
                }
            });
            // Windows suggests a rectangle that keeps the window the same physical size.
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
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
            with_state(|app| {
                app.tracking_mouse = false;
                app.mouse = None;
                app.pressed = None;
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The wheel delta is the high word of WPARAM, signed, in multiples of 120.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            on_wheel(hwnd, i32::from(delta));
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if on_key(hwnd, wparam.0 as u16) {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_LBUTTONDOWN => {
            let position = mouse_position(lparam);
            with_state(|app| {
                app.mouse = Some(position);
                app.pressed = app.button_at(position);
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let position = mouse_position(lparam);
            let clicked = with_state(|app| {
                app.mouse = Some(position);
                let under = app.button_at(position);
                let pressed = app.pressed.take();
                if under.is_some() && under == pressed {
                    under
                } else {
                    None
                }
            })
            .flatten();
            if let Some(button) = clicked {
                run_button(hwnd, button);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            // Dropping the state releases all Direct2D/DirectWrite objects.
            STATE.with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    slot.take();
                }
            });
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------------------------
// Frameless window plumbing
// ---------------------------------------------------------------------------------------------

/// Make the whole window client area. Returning 0 without touching the rectangle does that; the
/// only case that needs work is a maximised window: Windows places it so its invisible sizing
/// frame hangs over the screen edges, so the client area is set to the monitor's work area
/// instead (which also leaves room for ShellBar).
unsafe fn on_nc_calc_size(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) {
    if wparam.0 == 0 || IsIconic(hwnd).as_bool() || !IsZoomed(hwnd).as_bool() {
        return;
    }
    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
    // rgrc[0] is the rectangle Windows proposes for the window after the change.
    let monitor = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(monitor, &mut info).as_bool() {
        params.rgrc[0] = info.rcWork;
    }
}

/// Tell Windows what is under the pointer: drag area, resize edge, or ordinary content.
unsafe fn on_nc_hit_test(hwnd: HWND, lparam: LPARAM) -> LRESULT {
    // Screen coordinates, two signed 16-bit values packed into LPARAM.
    let mut point = POINT {
        x: i32::from((lparam.0 & 0xFFFF) as u16 as i16),
        y: i32::from(((lparam.0 >> 16) & 0xFFFF) as u16 as i16),
    };
    let _ = ScreenToClient(hwnd, &mut point);
    let mut client = RECT::default();
    if GetClientRect(hwnd, &mut client).is_err() {
        return LRESULT(HTCLIENT as isize);
    }
    let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
    let hit = chrome_logic::hit_test(
        point.x as f32,
        point.y as f32,
        (client.right - client.left) as f32,
        (client.bottom - client.top) as f32,
        scale,
        IsZoomed(hwnd).as_bool(),
    );
    let code = match hit {
        Hit::Client | Hit::Button(_) => HTCLIENT,
        Hit::Caption => HTCAPTION,
        Hit::Edge(Edge::Left) => HTLEFT,
        Hit::Edge(Edge::Right) => HTRIGHT,
        Hit::Edge(Edge::Top) => HTTOP,
        Hit::Edge(Edge::Bottom) => HTBOTTOM,
        Hit::Edge(Edge::TopLeft) => HTTOPLEFT,
        Hit::Edge(Edge::TopRight) => HTTOPRIGHT,
        Hit::Edge(Edge::BottomLeft) => HTBOTTOMLEFT,
        Hit::Edge(Edge::BottomRight) => HTBOTTOMRIGHT,
    };
    LRESULT(code as isize)
}

// ---------------------------------------------------------------------------------------------
// Frames and input
// ---------------------------------------------------------------------------------------------

unsafe fn request_frame(hwnd: HWND) {
    let start_timer = with_state(|app| {
        let first = !app.frame_timer;
        app.frame_timer = true;
        if first {
            app.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let Some(keep_going) = with_state(|app| app.step()) else {
        return;
    };
    with_state(|app| app.paint(hwnd));
    if !keep_going {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|app| app.frame_timer = false);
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
    let start_tracking = with_state(|app| {
        app.mouse = Some(position);
        let first = !app.tracking_mouse;
        app.tracking_mouse = true;
        first
    })
    .unwrap_or(false);

    if start_tracking {
        // Ask Windows for a WM_MOUSELEAVE, so the hover fades out when the pointer leaves.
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

/// Scroll the list with the wheel; the view eases to the new target.
unsafe fn on_wheel(hwnd: HWND, delta: i32) {
    with_state(|app| {
        let (count, row_h, view_h) = (app.folder.entries.len(), app.row_h(), app.view_h());
        app.scroll_target =
            list_logic::wheel_target(app.scroll_target, delta, row_h, count, view_h);
    });
    request_frame(hwnd);
}

/// Scroll the list with the keyboard. Returns false for keys we don't use, so Windows still
/// handles them (Alt+F4 and friends).
unsafe fn on_key(hwnd: HWND, key: u16) -> bool {
    let key = if key == VK_UP.0 {
        ScrollKey::LineUp
    } else if key == VK_DOWN.0 {
        ScrollKey::LineDown
    } else if key == VK_PRIOR.0 {
        ScrollKey::PageUp
    } else if key == VK_NEXT.0 {
        ScrollKey::PageDown
    } else if key == VK_HOME.0 {
        ScrollKey::Home
    } else if key == VK_END.0 {
        ScrollKey::End
    } else {
        return false;
    };
    with_state(|app| {
        let (count, row_h, view_h) = (app.folder.entries.len(), app.row_h(), app.view_h());
        app.scroll_target = list_logic::key_target(key, app.scroll_target, row_h, count, view_h);
    });
    request_frame(hwnd);
    true
}

unsafe fn run_button(hwnd: HWND, button: Button) {
    match button {
        Button::Minimize => {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        Button::Maximize => {
            let command = if IsZoomed(hwnd).as_bool() {
                SW_RESTORE
            } else {
                SW_MAXIMIZE
            };
            let _ = ShowWindow(hwnd, command);
        }
        Button::Close => {
            // The default handler destroys the window, which ends the message loop.
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
