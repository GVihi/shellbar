//! The volume flyout: its window, animation and input. How it looks is in `render_volume.rs`,
//! the system volume itself in `audio.rs`.
//!
//! It works like the other popups (`startmenu.rs`, `context_menu.rs`): its own window, `Gfx` and
//! thread-local state, sliding out from the bar's edge, never holding the state borrow across a
//! Win32 call that can dispatch messages. It closes on Esc, on losing activation and on a click
//! elsewhere on the bar.
//!
//! **Input:** click or drag the slider, scroll the wheel, or use the arrow keys; MUTE or the M
//! key toggles mute. While open it re-reads the volume a few times a second, so media keys and
//! other apps show up. After changing the volume it posts `WM_VOLUME_CHANGED` to the bar.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_RIGHT, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, KillTimer, LoadCursorW,
    PostMessageW, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos, CS_DROPSHADOW,
    HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_SHOWNORMAL, WA_INACTIVE,
    WM_ACTIVATE, WM_CAPTURECHANGED, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic, Spring};
use crate::appbar::Edge;
use crate::audio;
use crate::gfx::Gfx;
use crate::menu_math::{content_offset, reveal_height};
use crate::render_volume::{self, Controls};
use crate::theme;
use crate::util::{log, scale};
use crate::volume_logic::{self, Volume};

/// Posted to the bar after the flyout changed the volume, so its chip follows at once.
pub const WM_VOLUME_CHANGED: u32 = WM_USER + 4;

const WM_MOUSELEAVE: u32 = 0x02A3;
const FRAME_TIMER: usize = 1;
const POLL_TIMER: usize = 2;
const FRAME_MS: u32 = 16;
const POLL_MS: u32 = 250;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

struct Flyout {
    gfx: Gfx,
    bar: HWND,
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

    volume: Option<Volume>,
    shown_level: f32,
    /// The slider is being dragged.
    dragging: bool,
    mouse: Option<(f32, f32)>,
    mute_glow: f32,
    slider_glow: f32,
    settings_glow: f32,

    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    draw_error_logged: bool,
}

/// What a left button press landed on.
#[derive(Clone, Copy)]
enum Hit {
    Mute,
    Slider,
    Settings,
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
        // The slider accepts a few pixels beyond its ends, so 0% and 100% are easy to hit.
        let mut slider = controls.slider;
        slider.l -= 6.0 * self.scale;
        slider.r += 6.0 * self.scale;
        if controls.mute.contains(x, y) {
            Hit::Mute
        } else if slider.contains(x, y) {
            Hit::Slider
        } else if controls.settings.contains(x, y) {
            Hit::Settings
        } else {
            Hit::Nothing
        }
    }

    fn level_under_mouse(&self) -> Option<f32> {
        let (x, _) = self.mouse?;
        let slider = self.controls().slider;
        Some(volume_logic::level_at(x, slider.l, slider.r))
    }

    fn step(&mut self) -> (bool, bool, (i32, i32, i32, i32)) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        self.open.update(dt);

        let hit = self.hit();
        let glow = |on: bool| if on { 1.0 } else { 0.0 };
        let mut moving = approach(
            &mut self.mute_glow,
            glow(matches!(hit, Hit::Mute)),
            16.0,
            dt,
        );
        moving |= approach(
            &mut self.slider_glow,
            glow(self.dragging || matches!(hit, Hit::Slider)),
            16.0,
            dt,
        );
        moving |= approach(
            &mut self.settings_glow,
            glow(matches!(hit, Hit::Settings)),
            16.0,
            dt,
        );
        let level = self.volume.map_or(0.0, |v| v.level);
        // While dragging the handle stays under the pointer; other changes glide.
        if self.dragging {
            self.shown_level = level;
        } else {
            moving |= approach(&mut self.shown_level, level, 18.0, dt);
        }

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
        let scene = render_volume::Scene {
            scale: self.scale,
            width: self.width,
            full_h: self.full_h,
            offset: self.content_offset(),
            edge: self.edge,
            volume: self.volume,
            shown_level: self.shown_level,
            mute_glow: self.mute_glow,
            slider_glow: self.slider_glow,
            settings_glow: self.settings_glow,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let master = ease_out_cubic(self.open.value);
        let result = self
            .gfx
            .frame(hwnd, width, height, master, self.scale, |canvas| unsafe {
                render_volume::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("volume flyout draw failed: {error}"));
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
/// right edge of the bar's volume chip in bar client pixels; the flyout lines up with it.
pub unsafe fn toggle(bar: HWND, edge: Edge, chip_right: f32) {
    match with_state(|flyout| flyout.closing) {
        Some(false) => close(),
        _ => {
            destroy();
            if let Err(error) = try_open(bar, edge, chip_right) {
                log(&format!("volume flyout failed to open: {error}"));
            }
        }
    }
}

/// Start the close animation if the flyout is open. Safe to call at any time.
pub fn close() {
    let existed = with_state(|flyout| {
        flyout.closing = true;
        flyout.dragging = false;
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
        lpszClassName: w!("ShellBarVolume"),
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
    let full_h = theme::VOLUME_HEIGHT * s;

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
        w!("ShellBarVolume"),
        w!("ShellBar Volume"),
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

    let volume = audio::read();
    let mut open_spring = Spring::new(0.0);
    open_spring.target = 1.0;
    let flyout = Flyout {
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
        volume,
        shown_level: volume.map_or(0.0, |v| v.level),
        dragging: false,
        mouse: None,
        mute_glow: 0.0,
        slider_glow: 0.0,
        settings_glow: 0.0,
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
        WM_LBUTTONUP => {
            let was_dragging =
                with_state(|flyout| std::mem::take(&mut flyout.dragging)).unwrap_or(false);
            if was_dragging {
                // Sends WM_CAPTURECHANGED, so no borrow may be held.
                let _ = ReleaseCapture();
            }
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_state(|flyout| flyout.dragging = false);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // The wheel delta is the high word of WPARAM, signed, in multiples of 120.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            nudge(hwnd, f32::from(delta) / 120.0);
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

/// Pick up changes made elsewhere (media keys, another app, a different output device).
unsafe fn poll(hwnd: HWND) {
    let volume = audio::read();
    let changed = with_state(|flyout| {
        let changed = !flyout.dragging && flyout.volume != volume;
        if changed {
            flyout.volume = volume;
        }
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
    let (start_tracking, drag_to) = with_state(|flyout| {
        flyout.mouse = Some(mouse_position(lparam));
        let first = !flyout.tracking_mouse;
        flyout.tracking_mouse = true;
        let drag_to = flyout
            .dragging
            .then(|| flyout.level_under_mouse())
            .flatten();
        (first, drag_to)
    })
    .unwrap_or((false, None));

    if start_tracking {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut track);
    }
    if let Some(level) = drag_to {
        change_level(hwnd, level);
    }
    request_frame(hwnd);
}

unsafe fn on_button_down(hwnd: HWND, lparam: LPARAM) {
    let Some((hit, level, closing)) = with_state(|flyout| {
        flyout.mouse = Some(mouse_position(lparam));
        let hit = flyout.hit();
        if matches!(hit, Hit::Slider) && flyout.volume.is_some() && !flyout.closing {
            flyout.dragging = true;
        }
        (hit, flyout.level_under_mouse(), flyout.closing)
    }) else {
        return;
    };
    if closing {
        return;
    }
    match hit {
        Hit::Mute => toggle_mute(hwnd),
        Hit::Slider => {
            // Keep receiving the pointer while the button is held, even outside the window.
            SetCapture(hwnd);
            if let Some(level) = level {
                change_level(hwnd, level);
            }
        }
        Hit::Settings => {
            open_sound_settings();
            close();
        }
        Hit::Nothing => {}
    }
    request_frame(hwnd);
}

/// Esc closes, the arrows adjust, M toggles mute.
unsafe fn on_key(hwnd: HWND, key: u16) {
    if key == VK_ESCAPE.0 {
        close();
    } else if key == VK_UP.0 || key == VK_RIGHT.0 {
        nudge(hwnd, 1.0);
    } else if key == VK_DOWN.0 || key == VK_LEFT.0 {
        nudge(hwnd, -1.0);
    } else if key == u16::from(b'M') {
        toggle_mute(hwnd);
    }
}

unsafe fn nudge(hwnd: HWND, steps: f32) {
    if let Some(volume) = with_state(|flyout| flyout.volume).flatten() {
        change_level(hwnd, volume_logic::stepped(volume.level, steps));
    }
}

unsafe fn change_level(hwnd: HWND, level: f32) {
    if let Err(error) = audio::set_level(level) {
        log(&format!("setting the volume failed: {error}"));
    }
    after_change(hwnd);
}

unsafe fn toggle_mute(hwnd: HWND) {
    if let Some(volume) = with_state(|flyout| flyout.volume).flatten() {
        if let Err(error) = audio::set_muted(!volume.muted) {
            log(&format!("muting failed: {error}"));
        }
        after_change(hwnd);
    }
}

/// Show what the system now says, here and on the bar.
unsafe fn after_change(hwnd: HWND) {
    let volume = audio::read();
    let bar = with_state(|flyout| {
        flyout.volume = volume;
        flyout.bar
    });
    if let Some(bar) = bar {
        let _ = PostMessageW(Some(bar), WM_VOLUME_CHANGED, WPARAM(0), LPARAM(0));
    }
    request_frame(hwnd);
}

unsafe fn open_sound_settings() {
    let result = ShellExecuteW(
        None,
        w!("open"),
        w!("ms-settings:sound"),
        PCWSTR::null(),
        PCWSTR::null(),
        SW_SHOWNORMAL,
    );
    // Values of 32 or less are errors.
    if result.0 as isize <= 32 {
        log("could not open the sound settings");
    }
}
