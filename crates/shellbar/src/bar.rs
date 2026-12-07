//! The bar window: creation, message handling, timers and input. Drawing lives in `render.rs`,
//! state and animation in `model.rs`, Direct2D plumbing in `gfx.rs`.
//!
//! All mutable state lives in one `State` in a thread-local. Win32 can call back into our window
//! procedure while we are inside another Win32 call (for example `SendMessageTimeoutW` or
//! `SetWindowPos` dispatch messages to us), so the rule is: never hold the state borrow across a
//! Win32 call that can dispatch messages. Copy what you need out, drop the borrow, then call
//! Win32. `with_state` uses `try_borrow_mut` so a violation degrades to "skipped" instead of a
//! panic.
//!
//! **Frame loop:** nothing animates while the bar is idle. Anything that changes the picture
//! calls `request_frame`, which starts a ~60 fps timer; each tick advances the animations and
//! draws, and the timer stops by itself once everything has settled. A once-per-second tick
//! refreshes the stats and clock.

use std::cell::RefCell;
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use windows::core::{w, Error, Result, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::ABN_POSCHANGED;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, DispatchMessageW,
    GetAncestor, GetForegroundWindow, GetMessageW, IsIconic, KillTimer, LoadCursorW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW,
    SetForegroundWindow, SetTimer, ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW,
    GA_ROOTOWNER, IDC_ARROW, MA_NOACTIVATE, MSG, SW_MINIMIZE, SW_RESTORE, WM_CLOSE, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_USER, WNDCLASSW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::anim::ease_out_cubic;
use crate::appbar::{self, Edge};
use crate::apps::{self, App};
use crate::audio;
use crate::calendar_flyout;
use crate::context_math::MenuCommand;
use crate::context_menu;
use crate::gfx::Gfx;
use crate::model::{Hit, Layout, Model, SlotAction};
use crate::network;
use crate::network_flyout;
use crate::pins;
use crate::render;
use crate::startmenu;
use crate::stats::Sampler;
use crate::tasks;
use crate::theme;
use crate::thumbnail::{self, Target};
use crate::thumbnail_logic::{self, HoverAction};
use crate::util::{log, scale};
use crate::volume_flyout;
use crate::volume_logic;
use crate::winkey;

/// Callback message the shell sends us about appbar events (e.g. another appbar moved).
const WM_APPBAR: u32 = WM_USER + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

const TICK_TIMER: usize = 1;
const FRAME_TIMER: usize = 2;
const REFRESH_TIMER: usize = 3;
const WARM_TIMER: usize = 4;
/// One-shot timers for the window hover card (see `on_hover_changed`).
const HOVER_TIMER: usize = 5;
const HIDE_TIMER: usize = 6;
const FRAME_MS: u32 = 16;

/// How long the pointer rests on a window button before its hover card appears, and how long the
/// card lingers after the pointer left the buttons (so crossing the gap between two buttons does
/// not make it flicker away).
const HOVER_DELAY_MS: u32 = 450;
const HIDE_DELAY_MS: u32 = 220;

// Codes the shell hook sends in WPARAM (the "high bit" variants are the "rude"/flash ones).
const HSHELL_WINDOWACTIVATED: u32 = 4;
const HSHELL_REDRAW: u32 = 6;
const HSHELL_RUDEAPPACTIVATED: u32 = 0x8004;
const HSHELL_FLASH: u32 = 0x8006;

/// Message id from `RegisterWindowMessage("SHELLHOOK")`. It is only known at runtime, so it
/// can't be a `match` arm - an atomic lets the window procedure read it without touching `State`.
static SHELL_HOOK_MESSAGE: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

struct State {
    edge: Edge,
    gfx: Gfx,
    model: Model,
    sampler: Sampler,
    width: f32,
    height: f32,
    start: Instant,
    last_frame: Instant,
    frame_timer: bool,
    tracking_mouse: bool,
    tick: u32,
    draw_error_logged: bool,
}

impl State {
    fn new(edge: Edge, dpi: u32) -> Result<State> {
        let mut sampler = Sampler::new();
        let mut model = Model::new(dpi);
        model.stats = sampler.sample();
        let gfx = Gfx::new(dpi)?;
        // After `Gfx`, which initialises COM.
        model.volume = audio::read();
        model.network = network::status();
        Ok(State {
            edge,
            gfx,
            model,
            sampler,
            width: 0.0,
            height: 0.0,
            start: Instant::now(),
            last_frame: Instant::now(),
            frame_timer: false,
            tracking_mouse: false,
            tick: 0,
            draw_error_logged: false,
        })
    }

    fn layout(&self) -> Layout {
        Layout::compute(
            self.width,
            self.height,
            self.model.dpi,
            self.model.stats.battery.is_some(),
        )
    }

    /// Advance animations by the real time since the last frame. `true` = keep the timer running.
    fn step(&mut self) -> bool {
        let now = Instant::now();
        // Clamp so a stall (window drag, sleep) doesn't turn into one giant animation jump.
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.05);
        self.last_frame = now;
        let seconds = now.duration_since(self.start).as_secs_f32();
        let layout = self.layout();
        self.model.update(dt, seconds, &layout)
    }

    unsafe fn paint(&mut self, hwnd: HWND) {
        if self.width < 1.0 || self.height < 1.0 {
            return;
        }
        let layout = self.layout();
        let live: Vec<isize> = self
            .model
            .slots
            .iter()
            .map(|slot| slot.hwnd.0 as isize)
            .collect();
        self.gfx.prune_icons(&live);

        let (width, height, edge) = (self.width, self.height, self.edge);
        let master = ease_out_cubic(self.model.intro);
        let model = &self.model;
        let result = self.gfx.frame(
            hwnd,
            width as u32,
            height as u32,
            master,
            layout.scale,
            |canvas| unsafe { render::draw(canvas, model, &layout, edge, width, height) },
        );
        if let Err(error) = result {
            if !self.draw_error_logged {
                self.draw_error_logged = true;
                log(&format!("draw failed: {error}"));
            }
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Run `f` on the state, or return `None` if there is no state yet / it is already borrowed.
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let state = guard.as_mut()?;
        Some(f(state))
    })
}

// ---------------------------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------------------------

pub fn run(edge: Edge) -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();

        let class_name = w!("ShellBarWindow");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(Error::from_thread());
        }

        // Tool window: no taskbar button for ourselves. No-activate: clicking the bar must not
        // steal focus from the app you are working in.
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            class_name,
            w!("ShellBar"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;

        // State is created after the window because the DPI is only known once the window exists.
        // Messages sent during creation find no state and fall through to DefWindowProc.
        let dpi = GetDpiForWindow(hwnd).max(96);
        SHELL_HOOK_MESSAGE.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let state = State::new(edge, dpi)?;
        STATE.with(|cell| *cell.borrow_mut() = Some(state));

        if !appbar::register(hwnd, WM_APPBAR) {
            log("appbar registration failed; continuing without reserving screen space");
        }
        position(hwnd);

        // The shell hook tells us about window create/destroy/activate/flash events.
        if !RegisterShellHookWindow(hwnd).as_bool() {
            log("RegisterShellHookWindow failed; falling back to polling only");
        }
        // A lone press of the Windows key opens our start menu (and keeps Explorer's closed).
        if std::env::args().any(|arg| arg == "--no-win-key") {
            log("Windows key hook disabled by --no-win-key");
        } else if let Err(error) = winkey::install(hwnd) {
            log(&format!("Windows key hook failed: {error}"));
        }
        SetTimer(Some(hwnd), TICK_TIMER, 1000, None);
        SetTimer(Some(hwnd), WARM_TIMER, 2500, None);
        refresh(hwnd);
        request_frame(hwnd);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------------------------

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let hook_message = SHELL_HOOK_MESSAGE.load(Ordering::Relaxed);
    if hook_message != 0 && message == hook_message {
        on_shell_hook(hwnd, wparam.0 as u32, HWND(lparam.0 as *mut c_void));
        return LRESULT(0);
    }

    match message {
        WM_PAINT => {
            let icons_pending = with_state(|state| {
                state.paint(hwnd);
                state.gfx.app_icons_pending()
            })
            .unwrap_or(false);
            let _ = ValidateRect(Some(hwnd), None);
            if icons_pending {
                request_frame(hwnd);
            }
            LRESULT(0)
        }
        // We paint the whole client area ourselves; skipping the erase avoids flicker.
        WM_ERASEBKGND => LRESULT(1),
        // Clicking the bar must not activate it.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SIZE => {
            let width = (lparam.0 & 0xFFFF) as u32;
            let height = ((lparam.0 >> 16) & 0xFFFF) as u32;
            with_state(|state| {
                state.width = width as f32;
                state.height = height as f32;
                state.gfx.resize(width, height);
                state.model.dirty = true;
            });
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TICK_TIMER => on_tick(hwnd),
                FRAME_TIMER => on_frame(hwnd),
                REFRESH_TIMER => {
                    let _ = KillTimer(Some(hwnd), REFRESH_TIMER);
                    refresh(hwnd);
                }
                // One-shot, shortly after startup: read the app list now so the first click on
                // the menu button doesn't pay for it.
                // Pinned apps need that same list, so they are switched on right after it.
                WARM_TIMER => {
                    let _ = KillTimer(Some(hwnd), WARM_TIMER);
                    startmenu::warm_up();
                    pins::enable();
                    refresh(hwnd);
                }
                HOVER_TIMER => {
                    let _ = KillTimer(Some(hwnd), HOVER_TIMER);
                    show_thumbnail(hwnd);
                }
                HIDE_TIMER => {
                    let _ = KillTimer(Some(hwnd), HIDE_TIMER);
                    thumbnail::hide();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            on_mouse_move(hwnd, lparam);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with_state(|state| {
                state.tracking_mouse = false;
                state.model.hover = Hit::None;
            });
            // The pointer left the bar: no waiting, the hover card goes too.
            cancel_thumbnail(hwnd);
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP => {
            on_mouse_up(hwnd, message, lparam);
            LRESULT(0)
        }
        WM_APPBAR => {
            if wparam.0 as u32 == ABN_POSCHANGED {
                position(hwnd);
            }
            LRESULT(0)
        }
        winkey::WM_WIN_KEY => {
            match wparam.0 {
                winkey::MASK => winkey::inject_mask(),
                winkey::OPEN => {
                    if let Some(edge) = with_state(|state| state.edge) {
                        cancel_thumbnail(hwnd);
                        context_menu::close();
                        volume_flyout::close();
                        network_flyout::close();
                        calendar_flyout::close();
                        startmenu::toggle(hwnd, edge);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        context_menu::WM_MENU_COMMAND => {
            if let Some(command) = MenuCommand::from_index(wparam.0) {
                run_menu_command(hwnd, command);
            }
            LRESULT(0)
        }
        volume_flyout::WM_VOLUME_CHANGED => {
            refresh_volume(hwnd);
            LRESULT(0)
        }
        // Scrolling over the volume chip changes the volume.
        WM_MOUSEWHEEL => {
            // The wheel delta is the high word of WPARAM, signed, in multiples of 120.
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            on_wheel(hwnd, f32::from(delta) / 120.0);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            position(hwnd);
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as u32;
            with_state(|state| {
                state.model.set_dpi(dpi);
                if let Err(error) = state.gfx.set_dpi(dpi) {
                    log(&format!("font rebuild failed: {error}"));
                }
            });
            position(hwnd);
            request_frame(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), TICK_TIMER);
            let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
            let _ = KillTimer(Some(hwnd), HIDE_TIMER);
            thumbnail::destroy();
            context_menu::destroy();
            volume_flyout::destroy();
            network_flyout::destroy();
            calendar_flyout::destroy();
            winkey::uninstall();
            let _ = DeregisterShellHookWindow(hwnd);
            appbar::unregister(hwnd);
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
// Frames and timers
// ---------------------------------------------------------------------------------------------

/// Make sure frames are being produced. Cheap to call repeatedly.
unsafe fn request_frame(hwnd: HWND) {
    let start_timer = with_state(|state| {
        let first = !state.frame_timer;
        state.frame_timer = true;
        if first {
            state.last_frame = Instant::now();
        }
        first
    })
    .unwrap_or(false);
    if start_timer {
        SetTimer(Some(hwnd), FRAME_TIMER, FRAME_MS, None);
    }
}

unsafe fn on_frame(hwnd: HWND) {
    let keep_going = with_state(|state| state.step()).unwrap_or(false);
    // App icons (pinned buttons) are fetched a few per frame; keep going until they are all in.
    let icons_pending = with_state(|state| {
        state.paint(hwnd);
        state.gfx.app_icons_pending()
    })
    .unwrap_or(false);
    if !keep_going && !icons_pending {
        let _ = KillTimer(Some(hwnd), FRAME_TIMER);
        with_state(|state| state.frame_timer = false);
    }
}

/// Re-read the connection state and redraw the chip if it changed.
unsafe fn refresh_network(hwnd: HWND) {
    // Read with no borrow held: the Network List Manager is COM.
    let status = network::status();
    let changed = with_state(|state| {
        let changed = state.model.network != status;
        state.model.network = status;
        changed
    })
    .unwrap_or(false);
    if changed {
        request_frame(hwnd);
    }
}

/// Re-read the system volume and redraw the chip if it changed.
unsafe fn refresh_volume(hwnd: HWND) {
    // Read with no borrow held: Core Audio is COM.
    let volume = audio::read();
    let changed = with_state(|state| {
        let changed = state.model.volume != volume;
        state.model.volume = volume;
        changed
    })
    .unwrap_or(false);
    if changed {
        request_frame(hwnd);
    }
}

unsafe fn on_wheel(hwnd: HWND, steps: f32) {
    let volume = with_state(|state| {
        (state.model.hover == Hit::Volume)
            .then_some(state.model.volume)
            .flatten()
    })
    .flatten();
    if let Some(volume) = volume {
        if let Err(error) = audio::set_level(volume_logic::stepped(volume.level, steps)) {
            log(&format!("setting the volume failed: {error}"));
        }
        refresh_volume(hwnd);
    }
}

/// Once a second: new stats and a repaint for the clock; every fifth tick also re-poll the
/// window list in case a shell-hook notification was missed.
unsafe fn on_tick(hwnd: HWND) {
    let poll = with_state(|state| {
        let had_battery = state.model.stats.battery.is_some();
        state.model.stats = state.sampler.sample();
        if had_battery != state.model.stats.battery.is_some() {
            state.model.dirty = true;
        }
        state.tick = state.tick.wrapping_add(1);
        state.tick % 5 == 0
    })
    .unwrap_or(false);

    // Media keys and other apps change the volume behind our back.
    refresh_volume(hwnd);

    if poll {
        refresh_network(hwnd);
        refresh(hwnd);
    } else if pins::reload_if_changed() {
        // The start menu pinned or unpinned something: show it without waiting for the next poll.
        refresh(hwnd);
    }
    request_frame(hwnd);
}

// ---------------------------------------------------------------------------------------------
// Behaviour
// ---------------------------------------------------------------------------------------------

unsafe fn position(hwnd: HWND) {
    // Copy out of the state first: SetWindowPos re-enters the window procedure (WM_SIZE).
    if let Some((edge, height)) =
        with_state(|state| (state.edge, scale(theme::BAR_HEIGHT, state.model.dpi)))
    {
        appbar::set_position(hwnd, edge, height);
    }
}

/// Re-read the window list and focus. The model decides whether anything changed.
unsafe fn refresh(hwnd: HWND) {
    // Pinned apps: re-read them if the start menu changed them. This can enumerate the app list,
    // so like the window enumeration below it runs with no borrow held.
    pins::reload_if_changed();
    let specs = pins::specs();

    // Enumerating sends messages to other windows, so do it with no borrow held. Windows are only
    // identified (AppUserModelID, exe) when there are pins to match them against.
    let tasks = tasks::list(hwnd, !specs.is_empty());
    let foreground = GetAncestor(GetForegroundWindow(), GA_ROOTOWNER);

    let changed = with_state(|state| state.model.sync(&tasks, foreground, &specs)).unwrap_or(false);
    if changed {
        request_frame(hwnd);
    }
}

unsafe fn on_shell_hook(hwnd: HWND, code: u32, target: HWND) {
    match code {
        HSHELL_FLASH => {
            with_state(|state| state.model.set_flash(target, true));
        }
        HSHELL_REDRAW | HSHELL_WINDOWACTIVATED | HSHELL_RUDEAPPACTIVATED => {
            with_state(|state| state.model.set_flash(target, false));
        }
        _ => {}
    }
    refresh(hwnd);
    request_frame(hwnd);
}

/// Client coordinates are two signed 16-bit values packed into LPARAM.
fn mouse_position(lparam: LPARAM) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16;
    (f32::from(x), f32::from(y))
}

unsafe fn on_mouse_move(hwnd: HWND, lparam: LPARAM) {
    let (x, y) = mouse_position(lparam);
    let (changed, start_tracking, over_window) = with_state(|state| {
        let hit = state.model.hit_test(&state.layout(), x, y);
        let changed = state.model.hover != hit;
        state.model.hover = hit;
        let start_tracking = !state.tracking_mouse;
        state.tracking_mouse = true;
        // A launcher for an app that is not running has no window to preview.
        let over_window = matches!(hit, Hit::Slot(id)
            if state.model.slots.iter().any(|slot| slot.id == id && slot.alive && slot.has_window()));
        (changed, start_tracking, over_window)
    })
    .unwrap_or((false, false, false));

    // Ask Windows to send WM_MOUSELEAVE when the pointer leaves, so hover effects can fade out.
    if start_tracking {
        let mut track = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        let _ = TrackMouseEvent(&mut track);
    }
    if changed {
        on_hover_changed(hwnd, over_window);
        request_frame(hwnd);
    }
}

/// The pointer moved onto another button (or off the buttons): decide what the window hover card
/// does. It appears after a short rest on a window button, follows the pointer from button to
/// button at once while it is up, and goes away shortly after the pointer leaves the buttons.
unsafe fn on_hover_changed(hwnd: HWND, over_window: bool) {
    match thumbnail_logic::hover_action(over_window, thumbnail::is_open()) {
        HoverAction::ArmShow => {
            let _ = KillTimer(Some(hwnd), HIDE_TIMER);
            // Setting a timer that already exists restarts it.
            SetTimer(Some(hwnd), HOVER_TIMER, HOVER_DELAY_MS, None);
        }
        HoverAction::ShowNow => {
            let _ = KillTimer(Some(hwnd), HIDE_TIMER);
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
            show_thumbnail(hwnd);
        }
        HoverAction::ArmHide => {
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
            SetTimer(Some(hwnd), HIDE_TIMER, HIDE_DELAY_MS, None);
        }
        HoverAction::CancelShow => {
            let _ = KillTimer(Some(hwnd), HOVER_TIMER);
        }
    }
}

/// Show the hover card for the button under the pointer, if it still shows a window and no other
/// popup is open (the card would land on top of it).
unsafe fn show_thumbnail(hwnd: HWND) {
    if startmenu::is_open()
        || context_menu::is_open()
        || volume_flyout::is_open()
        || network_flyout::is_open()
        || calendar_flyout::is_open()
    {
        return;
    }
    // Copy what the card needs out of the state: opening it is Win32 work.
    let Some(Some((edge, target))) = with_state(|state| {
        let Hit::Slot(id) = state.model.hover else {
            return None;
        };
        let layout = state.layout();
        let slot = state
            .model
            .slots
            .iter()
            .find(|slot| slot.id == id && slot.alive && slot.has_window())?;
        let rect = state.model.slot_rect(slot, &layout);
        Some((
            state.edge,
            Target {
                hwnd: slot.hwnd,
                title: slot.title.clone(),
                left: rect.l,
                right: rect.r,
            },
        ))
    }) else {
        return;
    };
    thumbnail::show(hwnd, edge, &target);
}

/// Drop the pending hover card timers and fade the card out.
unsafe fn cancel_thumbnail(hwnd: HWND) {
    let _ = KillTimer(Some(hwnd), HOVER_TIMER);
    let _ = KillTimer(Some(hwnd), HIDE_TIMER);
    thumbnail::hide();
}

/// Left click: menu button toggles the start menu, a task button focuses (or minimises) that window,
/// a stats chip opens Task Manager. Middle click on a task closes it. Right click anywhere
/// opens the small system menu (Task Manager, shells, Quit; see `context_menu.rs`).
unsafe fn on_mouse_up(hwnd: HWND, message: u32, lparam: LPARAM) {
    let (x, y) = mouse_position(lparam);
    let Some((hit, edge)) =
        with_state(|state| (state.model.hit_test(&state.layout(), x, y), state.edge))
    else {
        return;
    };

    // Any click ends a hover: the button is about to do something.
    cancel_thumbnail(hwnd);

    // The bar never takes focus, so the start menu can't notice clicks on it by itself: any click
    // here dismisses it, except a left click on the menu button, which toggles it. The right-click
    // menu is dismissed the same way (a right click reopens it at the new position).
    context_menu::close();
    // The volume flyout likewise, except for a left click on its chip, which toggles it.
    if !matches!((message, hit), (WM_LBUTTONUP, Hit::Network)) {
        network_flyout::close();
    }
    if !matches!((message, hit), (WM_LBUTTONUP, Hit::Volume)) {
        volume_flyout::close();
    }
    if !matches!((message, hit), (WM_LBUTTONUP, Hit::Clock)) {
        calendar_flyout::close();
    }
    if !matches!((message, hit), (WM_LBUTTONUP, Hit::Menu)) {
        startmenu::close();
    }

    match (message, hit) {
        (WM_LBUTTONUP, Hit::Menu) => startmenu::toggle(hwnd, edge),
        (WM_RBUTTONUP, _) => context_menu::open(hwnd, edge),
        (WM_LBUTTONUP, Hit::Network) => {
            if let Some(right) = with_state(|state| state.layout().network.r) {
                network_flyout::toggle(hwnd, edge, right);
            }
        }
        (WM_LBUTTONUP, Hit::Volume) => {
            if let Some(right) = with_state(|state| state.layout().volume.r) {
                volume_flyout::toggle(hwnd, edge, right);
            }
        }
        (WM_LBUTTONUP, Hit::Clock) => {
            if let Some(right) = with_state(|state| state.layout().clock.r) {
                calendar_flyout::toggle(hwnd, edge, right);
            }
        }
        (WM_LBUTTONUP, Hit::Slot(id)) => {
            // Copy the action out so no borrow is held while Win32 runs.
            match with_state(|state| state.model.slot_action(id)) {
                Some(SlotAction::Window(target)) => {
                    toggle_window(target);
                    // Focus changes land a moment later; look again shortly after.
                    SetTimer(Some(hwnd), REFRESH_TIMER, 150, None);
                }
                // A pinned app that is not running: start it. Its button picks up the window
                // when it appears (the shell hook and the periodic poll both look for it).
                Some(SlotAction::Launch(app)) => {
                    launch_app(&app);
                    SetTimer(Some(hwnd), REFRESH_TIMER, 600, None);
                }
                Some(SlotAction::Nothing) | None => {}
            }
        }
        (WM_MBUTTONUP, Hit::Slot(id)) => {
            if let Some(SlotAction::Window(target)) =
                with_state(|state| state.model.slot_action(id))
            {
                let _ = PostMessageW(Some(target), WM_CLOSE, WPARAM(0), LPARAM(0));
                SetTimer(Some(hwnd), REFRESH_TIMER, 300, None);
            }
        }
        (WM_LBUTTONUP, Hit::Stats) => launch("taskmgr.exe", false),
        _ => {}
    }
}

/// Taskbar semantics: restore if minimised, minimise if already focused, otherwise focus.
unsafe fn toggle_window(target: HWND) {
    if IsIconic(target).as_bool() {
        let _ = ShowWindow(target, SW_RESTORE);
        let _ = SetForegroundWindow(target);
    } else if GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) == target {
        let _ = ShowWindow(target, SW_MINIMIZE);
    } else {
        let _ = SetForegroundWindow(target);
    }
}

/// Carry out an item picked in the right-click menu.
unsafe fn run_menu_command(hwnd: HWND, command: MenuCommand) {
    match command {
        MenuCommand::TaskManager => launch("taskmgr.exe", false),
        MenuCommand::CommandPrompt => launch("cmd.exe", true),
        MenuCommand::PowerShell => launch("powershell.exe", true),
        MenuCommand::Quit => {
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// Start a pinned app the same way the start menu does.
fn launch_app(app: &App) {
    if let Err(message) = apps::launch(app) {
        log(&message);
    }
}

fn launch(program: &str, own_console: bool) {
    let mut command = Command::new(program);
    if own_console {
        // CREATE_NEW_CONSOLE: console programs get their own window instead of inheriting ours.
        command.creation_flags(0x0000_0010);
    }
    if let Err(error) = command.spawn() {
        log(&format!("failed to start {program}: {error}"));
    }
}
