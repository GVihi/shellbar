//! Registering our window as an *appbar*.
//!
//! An appbar is how a window tells the shell "reserve this strip of the screen for me": maximised
//! windows then stop at its edge instead of covering it. Explorer's taskbar is one, and so is ours.
//! The protocol is: ABM_NEW once, then ABM_QUERYPOS -> adjust -> ABM_SETPOS whenever the
//! position needs (re)claiming, and ABM_REMOVE on exit.

use std::mem::size_of;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_BOTTOM, ABE_TOP, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, APPBARDATA,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SetWindowPos, HWND_TOPMOST, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE,
    SWP_SHOWWINDOW,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Top,
    Bottom,
}

impl Edge {
    fn as_abe(self) -> u32 {
        match self {
            Edge::Top => ABE_TOP,
            Edge::Bottom => ABE_BOTTOM,
        }
    }
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    }
}

/// Returns `false` if the shell refused the registration. The bar still works, it just won't
/// reserve screen space.
pub unsafe fn register(hwnd: HWND, callback_message: u32) -> bool {
    let mut data = appbar_data(hwnd);
    data.uCallbackMessage = callback_message;
    SHAppBarMessage(ABM_NEW, &mut data) != 0
}

pub unsafe fn unregister(hwnd: HWND) {
    let mut data = appbar_data(hwnd);
    SHAppBarMessage(ABM_REMOVE, &mut data);
}

/// Claim a strip of `height` pixels along `edge` of the primary monitor and move the window there.
///
/// TODO(multi-monitor): this only handles the primary monitor. Use `EnumDisplayMonitors` and one
/// bar window per monitor.
pub unsafe fn set_position(hwnd: HWND, edge: Edge, height: i32) {
    let screen_width = GetSystemMetrics(SM_CXSCREEN);
    let screen_height = GetSystemMetrics(SM_CYSCREEN);

    let mut data = appbar_data(hwnd);
    data.uEdge = edge.as_abe();
    data.rc = RECT {
        left: 0,
        top: 0,
        right: screen_width,
        bottom: screen_height,
    };

    // Ask where we may go: the shell shrinks the rect to avoid other appbars on the same edge...
    SHAppBarMessage(ABM_QUERYPOS, &mut data);

    // ...then we cut it down to our height and tell the shell what we actually take.
    match edge {
        Edge::Top => data.rc.bottom = data.rc.top + height,
        Edge::Bottom => data.rc.top = data.rc.bottom - height,
    }
    SHAppBarMessage(ABM_SETPOS, &mut data);

    let rc = data.rc;
    let _ = SetWindowPos(
        hwnd,
        Some(HWND_TOPMOST),
        rc.left,
        rc.top,
        rc.right - rc.left,
        rc.bottom - rc.top,
        SWP_NOACTIVATE | SWP_SHOWWINDOW,
    );
}
