//! The window hover card: a small Neon popup beside the bar with a live picture of the window
//! under the pointer. How it looks is in `render_thumbnail.rs`, its sizes and placement in
//! `thumbnail_logic.rs`.
//!
//! It works like the other popups (`volume_flyout.rs` and friends): its own window, `Gfx` and
//! thread-local state, never holding the state borrow across a Win32 call that can dispatch
//! messages. Unlike them it takes no input: the window answers `WM_NCHITTEST` with
//! `HTTRANSPARENT` and never activates, so it can't get in the way of the bar or of what is
//! underneath. It is shown, moved and hidden by the bar (`bar.rs`), which owns the hover delays.
//!
//! **The picture** is a DWM thumbnail (`DwmRegisterThumbnail`): DWM composes the live window into
//! a box of the card, over whatever the card itself draws there. A minimised window has nothing
//! to compose, and some windows refuse (an elevated window while we are not elevated); then the
//! box says so instead.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowRect, IsIconic, KillTimer,
    LoadCursorW, RegisterClassW, SetTimer, SetWindowPos, CS_DROPSHADOW, HTTRANSPARENT,
    HWND_TOPMOST, IDC_ARROW, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW, WM_DESTROY,
    WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::{approach, ease_out_cubic};
use crate::appbar::Edge;
use crate::gfx::Gfx;
use crate::render_thumbnail;
use crate::theme;
use crate::thumbnail_logic::{self, Card};
use crate::util::log;

const FRAME_TIMER: usize = 1;
const FRAME_MS: u32 = 16;

static CLASS_REGISTERED: AtomicBool = AtomicBool::new(false);

/// The button the card is for, as the bar describes it.
pub struct Target {
    /// The window to show.
    pub hwnd: HWND,
    pub title: String,
    /// The button's left and right edges, in bar client pixels. The card centres on them.
    pub left: f32,
    pub right: f32,
}

struct Shown {
    gfx: Gfx,
    edge: Edge,
    scale: f32,
    source: HWND,
    title: String,
    /// The DWM thumbnail id, when there is a live picture.
    thumbnail: Option<isize>,
    /// What the picture box says when there is no live picture.
    note: &'static str,
    card: Card,
    /// Screen position of the card's left edge, gliding towards `left_target` when the card
    /// moves from one button to the next.
    left: f32,
    left_target: f32,
    /// Screen position of the card's top edge once it has slid into place.
    top: f32,
    /// 0 = hidden, 1 = fully shown.
    open: f32,
    closing: bool,
    client_w: f32,
    client_h: f32,
    last_frame: Instant,
    frame_timer: bool,
    draw_error_logged: bool,
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(id) = self.thumbnail.take() {
            unsafe {
                let _ = DwmUnregisterThumbnail(id);
            }
        }
    }
}

/// What one animation step decided; carries no borrow, so the caller can run Win32 calls with it.
struct Frame {
    keep_going: bool,
    destroy: bool,
    /// Where the window goes: x, y, width, height.
    window: (i32, i32, i32, i32),
    /// The DWM thumbnail to update: its id, the box it fills and its opacity.
    picture: Option<(isize, RECT, u8)>,
}

impl Shown {
    fn step(&mut self) -> Frame {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;

        let open_target = if self.closing { 0.0 } else { 1.0 };
        let mut moving = approach(&mut self.open, open_target, 16.0, dt);
        moving |= approach(&mut self.left, self.left_target, 18.0, dt);

        let eased = ease_out_cubic(self.open);
        let slide = thumbnail_logic::slide_offset(
            eased,
            theme::THUMB_SLIDE * self.scale,
            self.edge == Edge::Top,
        );
        let window = (
            self.left.round() as i32,
            (self.top + slide).round() as i32,
            self.card.width as i32,
            self.card.height as i32,
        );
        let picture = self.thumbnail.map(|id| {
            let p = self.card.picture;
            let rect = RECT {
                left: p.l as i32,
                top: p.t as i32,
                right: p.r as i32,
                bottom: p.b as i32,
            };
            (id, rect, (eased * 255.0).round() as u8)
        });
        Frame {
            keep_going: self.closing || moving,
            destroy: self.closing && self.open <= 0.01,
            window,
            picture,
        }
    }

    unsafe fn paint(&mut self, hwnd: HWND) {
        if self.client_w < 1.0 || self.client_h < 1.0 {
            return;
        }
        let scene = render_thumbnail::Scene {
            scale: self.scale,
            edge: self.edge,
            card: self.card,
            title: &self.title,
            note: self.note,
        };
        let (width, height) = (self.client_w as u32, self.client_h as u32);
        let master = ease_out_cubic(self.open);
        let result = self
            .gfx
            .frame(hwnd, width, height, master, self.scale, |canvas| unsafe {
                render_thumbnail::draw(canvas, &scene)
            });
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("hover card draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<Shown>> = const { RefCell::new(None) };
    /// The card's window handle, kept outside `STATE` so it can be used without a borrow.
    static CARD_HWND: Cell<isize> = const { Cell::new(0) };
}

fn with_state<R>(f: impl FnOnce(&mut Shown) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

fn current_hwnd() -> Option<HWND> {
    let raw = CARD_HWND.with(|cell| cell.get());
    (raw != 0).then_some(HWND(raw as *mut std::ffi::c_void))
}

// ---------------------------------------------------------------------------------------------
// Public entry points (called by the bar)
// ---------------------------------------------------------------------------------------------

/// Is the card up (and not on its way out)?
pub fn is_open() -> bool {
    with_state(|card| !card.closing).unwrap_or(false)
}

/// Show the card for `target`: open it, or, if it is already up for another window, move it over
/// to this one. Nothing happens if it is already showing this window.
pub unsafe fn show(bar: HWND, edge: Edge, target: &Target) {
    let same = with_state(|card| (!card.closing).then_some(card.source == target.hwnd)).flatten();
    match same {
        Some(true) => {}
        Some(false) => retarget(bar, edge, target),
        // Nothing up, or on its way out: start afresh.
        None => {
            destroy();
            if let Err(error) = try_open(bar, edge, target) {
                log(&format!("hover card failed to open: {error}"));
            }
        }
    }
}

/// Start the fade-out if the card is up. Safe to call at any time.
pub fn hide() {
    let existed = with_state(|card| card.closing = true);
    if existed.is_some() {
        if let Some(hwnd) = current_hwnd() {
            unsafe { request_frame(hwnd) };
        }
    }
}

/// Remove the card at once, without animation.
pub unsafe fn destroy() {
    if let Some(hwnd) = current_hwnd() {
        let _ = DestroyWindow(hwnd);
    }
}

// ---------------------------------------------------------------------------------------------
// Picture and placement
// ---------------------------------------------------------------------------------------------

/// What `attach` found out about a window's picture.
struct Picture {
    thumbnail: Option<isize>,
    /// The window's size in pixels, when there is a live picture.
    size: Option<(f32, f32)>,
    note: &'static str,
}

impl Picture {
    fn none(note: &'static str) -> Picture {
        Picture {
            thumbnail: None,
            size: None,
            note,
        }
    }
}

/// Ask DWM to compose `source` into the card window. It does not appear until
/// `apply_picture` gives it a box.
unsafe fn attach(card_window: HWND, source: HWND) -> Picture {
    // A minimised window is not rendered, so there is nothing for DWM to show.
    if IsIconic(source).as_bool() {
        return Picture::none("MINIMISED");
    }
    let Ok(id) = DwmRegisterThumbnail(card_window, source) else {
        return Picture::none("NO PREVIEW");
    };
    match DwmQueryThumbnailSourceSize(id) {
        Ok(size) if size.cx > 0 && size.cy > 0 => Picture {
            thumbnail: Some(id),
            size: Some((size.cx as f32, size.cy as f32)),
            note: "",
        },
        _ => {
            let _ = DwmUnregisterThumbnail(id);
            Picture::none("NO PREVIEW")
        }
    }
}

/// Put the thumbnail in its box, at `opacity` (0..255).
unsafe fn apply_picture(id: isize, rect: RECT, opacity: u8) {
    let properties = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION
            | DWM_TNP_OPACITY
            | DWM_TNP_VISIBLE
            | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: rect,
        rcSource: RECT::default(),
        opacity,
        fVisible: true.into(),
        // The whole window, frame included, as the Windows taskbar shows it.
        fSourceClientAreaOnly: false.into(),
    };
    let _ = DwmUpdateThumbnailProperties(id, &properties);
}

/// Where the card goes on screen for a button spanning `slot_left..slot_right` (bar client
/// pixels): its left and top edges.
unsafe fn place(
    bar: HWND,
    edge: Edge,
    scale: f32,
    card: &Card,
    slot_left: f32,
    slot_right: f32,
) -> Result<(f32, f32)> {
    let mut bar_rect = RECT::default();
    GetWindowRect(bar, &mut bar_rect)?;
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let monitor = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
    let (monitor_left, monitor_right) = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        (info.rcMonitor.left, info.rcMonitor.right)
    } else {
        (bar_rect.left, bar_rect.right)
    };

    let margin = theme::MARGIN_X * scale;
    let center = bar_rect.left as f32 + (slot_left + slot_right) / 2.0;
    let left = thumbnail_logic::card_left(
        center,
        card.width,
        monitor_left as f32 + margin,
        monitor_right as f32 - margin,
    );
    let top = thumbnail_logic::card_top(
        edge == Edge::Top,
        bar_rect.top as f32,
        bar_rect.bottom as f32,
        card.height,
        theme::THUMB_GAP * scale,
    );
    Ok((left, top))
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
        lpszClassName: w!("ShellBarThumbnail"),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        return Err(Error::from_thread());
    }
    CLASS_REGISTERED.store(true, Ordering::Relaxed);
    Ok(())
}

unsafe fn try_open(bar: HWND, edge: Edge, target: &Target) -> Result<()> {
    let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
    ensure_class(instance)?;

    let dpi = GetDpiForWindow(bar).max(96);
    let scale = dpi as f32 / 96.0;

    // Hidden until the first frame places it. No-activate: it must never take focus.
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
        w!("ShellBarThumbnail"),
        w!("ShellBar Preview"),
        WS_POPUP,
        0,
        0,
        1,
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

    let picture = attach(hwnd, target.hwnd);
    let card = Card::compute(picture.size, scale);
    let (left, top) = match place(bar, edge, scale, &card, target.left, target.right) {
        Ok(placed) => placed,
        Err(error) => {
            if let Some(id) = picture.thumbnail {
                let _ = DwmUnregisterThumbnail(id);
            }
            let _ = DestroyWindow(hwnd);
            return Err(error);
        }
    };

    let shown = Shown {
        gfx,
        edge,
        scale,
        source: target.hwnd,
        title: target.title.clone(),
        thumbnail: picture.thumbnail,
        note: picture.note,
        card,
        left,
        left_target: left,
        top,
        open: 0.0,
        closing: false,
        client_w: 1.0,
        client_h: 1.0,
        last_frame: Instant::now(),
        frame_timer: false,
        draw_error_logged: false,
    };
    STATE.with(|cell| *cell.borrow_mut() = Some(shown));
    CARD_HWND.with(|cell| cell.set(hwnd.0 as isize));
    request_frame(hwnd);
    Ok(())
}

/// The card is up for another window: give it this window's picture and title, and let it glide
/// across to this button.
unsafe fn retarget(bar: HWND, edge: Edge, target: &Target) {
    let Some(hwnd) = current_hwnd() else {
        return;
    };
    // The DWM calls run with no borrow held.
    if let Some(id) = with_state(|card| card.thumbnail.take()).flatten() {
        let _ = DwmUnregisterThumbnail(id);
    }
    let picture = attach(hwnd, target.hwnd);
    let release = |picture: &Picture| {
        if let Some(id) = picture.thumbnail {
            let _ = DwmUnregisterThumbnail(id);
        }
    };

    let Some(scale) = with_state(|card| card.scale) else {
        release(&picture);
        return;
    };
    let card = Card::compute(picture.size, scale);
    let Ok((left, top)) = place(bar, edge, scale, &card, target.left, target.right) else {
        release(&picture);
        return;
    };

    let applied = with_state(|shown| {
        shown.source = target.hwnd;
        shown.title.clone_from(&target.title);
        shown.thumbnail = picture.thumbnail;
        shown.note = picture.note;
        shown.card = card;
        shown.left_target = left;
        shown.top = top;
    });
    if applied.is_none() {
        release(&picture);
        return;
    }
    request_frame(hwnd);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            with_state(|card| card.paint(hwnd));
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        // The card is only to look at: mouse events fall through to whatever is underneath.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|card| {
                card.client_w = width as f32;
                card.client_h = height as f32;
                card.gfx.resize(width, height);
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == FRAME_TIMER {
                on_frame(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            CARD_HWND.with(|cell| cell.set(0));
            // Dropping the state also gives the DWM thumbnail back.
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
// Frames
// ---------------------------------------------------------------------------------------------

unsafe fn request_frame(hwnd: HWND) {
    let start_timer = with_state(|card| {
        let first = !card.frame_timer;
        card.frame_timer = true;
        if first {
            card.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let Some(frame) = with_state(|card| card.step()) else {
        return;
    };
    if frame.destroy {
        let _ = DestroyWindow(hwnd);
        return;
    }
    // Moving and resizing send messages to us (WM_SIZE), so no state borrow may be held here.
    let (x, y, width, height) = frame.window;
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        x,
        y,
        width,
        height,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
    if let Some((id, rect, opacity)) = frame.picture {
        apply_picture(id, rect, opacity);
    }
    with_state(|card| card.paint(hwnd));
    if !frame.keep_going {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|card| card.frame_timer = false);
    }
}
