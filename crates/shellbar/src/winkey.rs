//! The Windows key: a lone press opens our start menu instead of Windows' own.
//!
//! A low-level keyboard hook (`WH_KEYBOARD_LL`) sees every key before any app does. It runs on the
//! thread that installed it (the bar's UI thread, whose message loop it needs) and Windows removes
//! hooks that answer too slowly, so the hook procedure only classifies the key and posts a message
//! to the bar. The real work happens in the bar's window procedure:
//!
//! * `MASK` (Win was pressed): press and release an unassigned key while Win is still down.
//!   Windows opens its own Start menu only when Win is released with *nothing* pressed in between,
//!   so this makes it skip that. It is done from the message loop, not inside the hook, so it is
//!   certain to arrive after the real Win-down.
//! * `OPEN` (a lone press ended): toggle our menu.
//!
//! The hook never swallows a key. Win+E, Win+Shift+S, Win+L and every other combo reach Windows
//! untouched, and no key can get stuck. If this goes wrong the worst outcome is that Windows'
//! Start menu opens as well. `--no-win-key` on the command line turns the hook off.
//!
//! The decision of what counts as a lone press is in `winkey_logic.rs`.

use std::cell::Cell;

use windows::core::{Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_INJECTED, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_USER,
};

use crate::winkey_logic::{event_for, WinKey};

/// Posted to the bar window; `wparam` says what to do (`MASK` or `OPEN`).
pub const WM_WIN_KEY: u32 = WM_USER + 2;
pub const MASK: usize = 0;
pub const OPEN: usize = 1;

/// VK 0xE8 is documented as "unassigned": no shortcut or app reacts to it.
const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

thread_local! {
    static KEY: Cell<WinKey> = const { Cell::new(WinKey::new()) };
    static HOOK: Cell<isize> = const { Cell::new(0) };
    /// The bar window the hook posts to.
    static TARGET: Cell<isize> = const { Cell::new(0) };
}

/// Install the hook. Call on the UI thread, after the bar window exists.
pub unsafe fn install(bar: HWND) -> Result<()> {
    let instance = GetModuleHandleW(PCWSTR::null())?;
    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Some(instance.into()), 0)?;
    HOOK.with(|cell| cell.set(hook.0 as isize));
    TARGET.with(|cell| cell.set(bar.0 as isize));
    Ok(())
}

/// Remove the hook (safe to call when none is installed).
pub unsafe fn uninstall() {
    let raw = HOOK.with(|cell| cell.replace(0));
    if raw != 0 {
        let _ = UnhookWindowsHookEx(HHOOK(raw as *mut std::ffi::c_void));
    }
    TARGET.with(|cell| cell.set(0));
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        // Keys we injected ourselves (the mask key) must not count as the user's.
        if !info.flags.contains(LLKHF_INJECTED) {
            let down = match wparam.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                WM_KEYUP | WM_SYSKEYUP => Some(false),
                _ => None,
            };
            if let Some(event) = down.and_then(|down| event_for(info.vkCode, down)) {
                let reaction = KEY.with(|cell| {
                    let mut key = cell.get();
                    let reaction = key.event(event);
                    cell.set(key);
                    reaction
                });
                if reaction.mask {
                    notify(MASK);
                }
                if reaction.open {
                    notify(OPEN);
                }
            }
        }
    }
    // Always pass the key on.
    CallNextHookEx(None, code, wparam, lparam)
}

fn notify(what: usize) {
    let target = TARGET.with(|cell| cell.get());
    if target != 0 {
        let hwnd = HWND(target as *mut std::ffi::c_void);
        let _ = unsafe { PostMessageW(Some(hwnd), WM_WIN_KEY, WPARAM(what), LPARAM(0)) };
    }
}

/// Press and release the unassigned key, but only if Win is still held (a very quick tap may
/// already be over, in which case there is nothing left to mask).
pub unsafe fn inject_mask() {
    if !KEY.with(|cell| cell.get().held()) {
        return;
    }
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: MASK_KEY,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}
