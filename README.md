# ShellBar

A custom Windows taskbar in Rust, drawn with Direct2D in a cyberpunk "Neon" style. It registers as an
*appbar* (so maximised windows stop at its edge), lists open windows as animated buttons, shows live
CPU / RAM / battery gauges and a clock, and runs **next to Explorer** while you develop. It can later
replace Explorer as the shell.

## Prerequisites

- Rust (rustup) with the MSVC toolchain, plus MSVC Build Tools ("Desktop development with C++"). Already done.
- VS Code with the extensions in `.vscode/extensions.json` (`rust-analyzer`, `ms-vscode.cpptools` for F5 debugging, `even-better-toml`).
- PowerShell scripts may be blocked by the default execution policy. Either call them as
  `powershell -ExecutionPolicy Bypass -File scripts\run.ps1`, or once run
  `Set-ExecutionPolicy -Scope CurrentUser RemoteSigned`.

## Everyday workflow

| What | How |
|---|---|
| Build + run (debug, docked **top**, Explorer untouched) | `scripts\run.ps1` or task **run (top bar, alongside Explorer)** |
| Debug with breakpoints | F5 (`Debug shellbar (top edge)`) |
| Build only | `Ctrl+Shift+B` or `scripts\build.ps1` (`-Release` for optimised) |
| Lint | task **cargo clippy** |
| Stop it | right-click the bar -> **Quit ShellBar**, or `scripts\stop.ps1` |

Controls: left-click a task button to focus it (click again to minimise, click when minimised to restore),
middle-click closes that window, left-click `>_` opens the start menu (type to search, Up/Down + Enter or click to launch;
right-click a row or Ctrl+P pins it, the last few launches are listed under RECENT; Esc clears the search,
then closes; clicking away closes too). The strip under the list has the power buttons: LOCK and SLEEP run
at once, LOGOUT / RESTART / SHUTDOWN turn magenta and ask "SURE?" - click again within 3 seconds to run them
(Esc or clicking elsewhere calls it off), right-click anywhere opens the small system menu (Task Manager, shells, Quit),
left-click a CPU/RAM/battery chip opens Task Manager.

**Network:** the NET chip shows WIFI, LAN, LOCAL (no internet) or OFF, refreshed every five seconds. Click it
for the connection's name and the Wi-Fi networks in range. Clicking (or Enter on) a saved network connects; a
new one opens the Windows Wi-Fi settings for the password. Windows 11 24H2 and later only lists networks with
location access turned on; the flyout says so and links to that setting.

**Volume:** the VOL chip shows the default output's volume. Scroll over it to change the volume, or click it
for a flyout with a slider (click, drag, wheel or arrow keys), MUTE (or the M key) and a link to the Windows
sound settings. Changes made elsewhere show on the chip within a second.

**Calendar:** click the clock for a month view (weeks start on Monday, today is lit). The arrow buttons,
the mouse wheel and Left / Right (or PageUp / PageDown) step months, Up / Down step years, TODAY (or
Home, or T) jumps back to the current month, and clicking a grey day of a neighbouring month moves there.
DATE & TIME opens the Windows date and time settings. Esc or clicking away closes it.

**Window previews:** rest the pointer on a window button for a moment and a card with the window's title and
a live picture of it appears beside the bar. While it is up it follows the pointer from button to button at once,
and it goes away shortly after the pointer leaves the buttons, on any click, or when the pointer leaves the bar.
It never takes the mouse or the focus (clicks fall through it). A minimised window has nothing to show, so its box
says MINIMISED; a window DWM won't share (an elevated one, while the bar is not elevated) says NO PREVIEW. No card
appears while the start menu, the right-click menu or a flyout is open.

**Pinned apps:** pin an app in the start menu (right-click a row or Ctrl+P) and it gets a button at the left of
the bar. While the app is not running it is a small, dimmed icon button; click it to launch. When the app opens
a window, the same button grows into that window's button (click to focus or minimise, middle-click to close),
and when the window closes it shrinks back to the launcher. Pinned buttons stay in pin order, before the
other windows. A second window of a pinned app gets its own plain button. Pins are loaded a couple of
seconds after startup (they need the app list) and follow changes made in the start menu within a second.

**Windows key:** a lone press of the Windows key (down and up with nothing in between) opens the start menu
instead of Windows' own; pressing it again closes it. Combos (Win+E, Win+Shift+S, Win+L ...) are never touched.
It works through a keyboard hook that only listens and never swallows a key, plus a harmless unassigned
key press that makes Windows skip its own Start menu. Start the bar with `--no-win-key` to turn it off.
If the Windows Start menu still opens as well, the masking key arrived too late (see `src/winkey.rs`).

Panics and startup failures are written to `%TEMP%\shellbar.log`; release builds have no console.

## What the bar shows

- **Task buttons** keep their position: a window keeps its slot while it exists, new windows are appended,
  closed ones shrink away. Focusing a window never reorders anything.
- Focused window: cyan glow and a bright bar that grows along its bottom edge. Hover fades in a highlight.
- An app that flashes for attention (taskbar flashing) pulses magenta until you focus it.
- **CPU / RAM** chips with segmented gauges that fill smoothly and shift cyan -> yellow -> magenta as load rises.
  A **BAT** chip appears only on machines with a battery (it shows CHG while charging).
- Clock with weekday/date and a seconds line.
- A neon strip on the desktop-facing edge that draws itself at startup and gets an occasional light sweep.

## Workspace

The repo is a Cargo workspace. Plain `cargo build` / `cargo run` at the root build and run the bar
(`default-members`), and `target\release\shellbar.exe` is where it always was. The other crates:

| What | How |
|---|---|
| Run the file manager (debug) | `scripts\run-files.ps1` or `cargo run -p filemanager` |
| Build everything | `cargo build --workspace` |
| Lint / test everything | `cargo clippy --workspace --all-targets` / `cargo test --workspace` |

The file manager's plan is in [`crates/filemanager/roadmap.md`](crates/filemanager/roadmap.md).
`filemanager.exe C:\some\folder` opens that folder (no argument: your profile folder); the wheel, Up / Down,
PageUp / PageDown and Home / End scroll the list.

`neon-ui` holds what both apps share (palette, animation, the Direct2D canvas), so a restyle
happens in one place. Sizes and scenes stay in each app.

## Layout

```
Cargo.toml              workspace: members, shared windows dependency, release profile
.cargo/config.toml      static CRT (no VC++ redistributable needed)
crates/neon-ui/         the shared Neon look (a library used by the bar and the file manager)
  src/palette.rs        colours and colour helpers
  src/gfx.rs            Direct2D / DirectWrite / WIC plumbing and drawing helpers (Canvas)
  src/anim.rs           springs and easing
  src/geom.rs, util.rs  Rect, DPI scaling, per-app file logger
crates/filemanager/     the file manager (work in progress: a themed window listing one folder)
  src/window.rs         window, title bar hit-testing, hover and scroll animation, wheel and keys
  src/model.rs          WHAT is shown: the folder and its sorted entries (std::fs, unit-tested)
  src/list_logic.rs     list scroll / visible-range / scroll bar maths (pure, unit-tested)
  src/chrome_logic.rs   window and list layout and hit-test maths (pure, unit-tested)
  src/render.rs         the Neon scene;  src/theme.rs: its sizes
crates/shellbar/        the bar. Paths below are relative to it:
src/main.rs             entry point, DPI awareness, --edge argument
src/bar.rs              window class, message loop, timers, input, frame loop
src/model.rs            WHAT the bar is: slots (stable order), hover/focus, stats, animation state, layout
src/render.rs           HOW it looks: the Neon scene (reads the model, draws through the canvas)
src/theme.rs            the bar's sizes; the colours come from neon-ui's palette (re-exported here)
src/stats.rs            CPU / RAM / battery sampling
src/appbar.rs           SHAppBarMessage wrapper: reserve a screen strip on an edge
src/context_menu.rs     right-click menu popup: window, slide-in, input
src/render_context.rs   the right-click menu's Neon scene
src/context_math.rs     its items, layout, key selection and placement (pure, unit-tested)
src/network_flyout.rs   network flyout: window, list input, connecting
src/render_network.rs   the flyout's Neon scene
src/network_logic.rs    chip words, list ordering, what a click does (pure, unit-tested)
src/network.rs          connection status (Network List Manager) and Wi-Fi (WLAN API)
src/volume_flyout.rs    volume flyout: window, slider input
src/render_volume.rs    the flyout's Neon scene and where its controls are
src/volume_logic.rs     slider and wheel maths (pure, unit-tested)
src/audio.rs            reads and sets the system volume (Core Audio)
src/calendar_flyout.rs  calendar flyout: window, month changes, input
src/render_calendar.rs  the flyout's Neon scene and where its controls are
src/calendar_logic.rs   month grid, weekdays, month stepping, click-to-cell (pure, unit-tested)
src/thumbnail.rs        window hover card: window, DWM live picture (DwmRegisterThumbnail), fade and slide
src/render_thumbnail.rs the card's Neon scene (the picture itself is drawn by DWM over its box)
src/thumbnail_logic.rs  hover delays, card size and placement, slide (pure, unit-tested)
src/startmenu.rs        start menu popup: window, slide-in spring, scrolling, input
src/render_menu.rs      the popup's Neon scene
src/menu_math.rs        popup sizing / scroll maths (pure, unit-tested)
src/entry.rs            the App type (name + id) and its launch target
src/fuzzy.rs            fuzzy scoring for the search box (pure, unit-tested)
src/usage.rs            pinned and recent apps, saved in %LOCALAPPDATA%\ShellBar\startmenu.txt
src/pins.rs             the pinned apps for the bar: reloads when the file changes, resolves each pin's exe
src/pin_match.rs        which window belongs to which pin (AppUserModelID or exe path; pure, unit-tested)
src/menu_list.rs        which rows to show: sections or ranked results; keyboard selection
src/winkey_logic.rs     what counts as a lone Windows-key press (pure, unit-tested)
src/util.rs             log() writing to %TEMP%\shellbar.log (the rest is in neon-ui)
src/winkey.rs           the low-level keyboard hook; a lone Win press opens the start menu
src/power_logic.rs      the power actions and their click-again-to-confirm rule (pure, unit-tested)
src/power.rs            runs them: LockWorkStation, SetSuspendState, shutdown.exe
src/apps.rs             app list from shell:AppsFolder (classic + Store apps) and launching them; `--list-apps` prints it
src/tasks.rs            which windows get a button (+ titles and icons)
scripts/                build / run / stop / install-shell / restore-shell / run-files
.vscode/                rust-analyzer, tasks, debug configs
```

## How the animation works

Nothing runs while the bar is idle. Anything that changes the picture (a window opens, the mouse moves
over a button, focus changes) asks for frames; a ~60 fps timer then advances every animation and redraws,
and **stops by itself once everything has settled**. A once-per-second tick refreshes the stats and clock.
So the bar costs almost nothing at rest, and about one cheap frame per second.

Movement uses springs (`anim::Spring`, slightly under-damped for a bit of snap); fades and hovers use
exponential easing (`anim::approach`).

## Restyling / adding a second theme

The look is split on purpose: `theme.rs` (palette + sizes) and `render.rs` (shapes). A different style
(for example clean/minimal glass) means a second `render` module that draws the same `Model` with the
same `Canvas` helpers. The glow is faked with a few wide faint strokes (`Canvas::glow_geo`), so it works
in software rendering too.

## Things worth knowing

- **Re-entrancy.** Win32 can call your window procedure from inside another Win32 call. State lives in a
  `RefCell` in `bar.rs`; never hold its borrow across a call that can pump messages (see the comment at
  the top of `bar.rs`).
- **GPU vs software.** Direct2D uses the GPU when it can and falls back to software on its own. In a VM you
  will usually get software rendering; that is fine for a 44px bar.
- **Primary monitor only** for now (`appbar::set_position`). Multi-monitor means one bar window per monitor.
- Both popups, the start menu and the right-click menu, are our own themed windows. The right-click menu
  slides out from the bar at the pointer; Up/Down and Enter work in it, Esc or clicking away closes it.

## Running it as the real shell (later, VM only)

Don't do this until the bar is solid. **Take a VM checkpoint first.**

1. `scripts\install-shell.ps1` builds release, copies the exe to `%LOCALAPPDATA%\ShellBar`, and sets the
   per-user `HKCU\...\Winlogon\Shell` value. Nothing machine-wide changes.
2. Sign out and in. You'll get ShellBar with no desktop icons, no wallpaper, no tray and no Start menu. Explorer
   was providing all of those.
3. Recover with `Ctrl+Shift+Esc` -> *File -> Run new task* -> `powershell`, then
   `scripts\restore-shell.ps1 -StartExplorer`. Or revert the checkpoint.

## Suggested next steps

1. More on the hover card: per-window CPU, and media/volume info
2. System tray (the hard part: host a `Shell_TrayWnd` window so `Shell_NotifyIcon` reaches you)
3. Multi-monitor bars
4. Transparency / acrylic backdrop via `DwmSetWindowAttribute`
5. Window borders (DWM attributes), then the file manager
