# File manager roadmap

Throughout the entire project we keep the clean, animated cyberpunk theme (`neon-ui`). Every new surface (lists, popups, dialogs, transitions) should match it, and the file manager should feel like part of ShellBar, not a separate app.

## Ground rules

- **Same shape as the bar:** a `model` (WHAT is shown: entries, selection, scroll, navigation) and a `render` (HOW it looks), with a thin Win32 layer on top. Nothing blocks the UI thread.
- **Pure logic gets its own module and unit tests** (`*_logic.rs`, like the bar's): sorting, selection, layout and hit-testing, breadcrumb maths, rubber-band maths. These are the parts a mistake would hide in.
- **Share only when there is a second user.** If the bar and the file manager both need a piece (the right-click menu, fuzzy search, scrolling maths, the icon cache), it moves into `neon-ui` at that moment, not before.
- **Shell items for the namespace, `std::fs` for plain data.** Windows' own shell objects (`IShellItem`, `IShellFolder`) give us virtual folders (This PC, Recycle Bin, network), icons, thumbnails, context menus and drag and drop. `std::fs` stays for simple, testable things.

## 0. The window (done)

- **Frameless Neon window** (done): own title bar, minimise / maximise / close with hover, snapping and edge resizing, per-monitor DPI, maximised size respects ShellBar's reserved strip.
- **Hit-test and button maths** (done): `chrome_logic.rs`, unit-tested.

## 1. Decisions to settle before building much (spikes, a day each)

These shape everything after them, so try each on a throwaway branch first.

- **Text input.** Rename, the address bar and search need a text box. A native `EDIT` child control (styled through `WM_CTLCOLOREDIT`) gives IME, clipboard and selection for free; a custom Direct2D text field (`IDWriteTextLayout::HitTestPoint` for caret and selection) looks right but means writing selection, clipboard and IME ourselves. Recommended: start native, replace it later if the look demands it.
- **Threading and COM.** Enumerate folders on a worker thread and post the result to the UI thread with `PostMessage`. Shell objects don't travel freely between COM apartments, so pass paths or PIDLs, not interface pointers.
- **Entry model.** One `Vec<Entry>` per folder (name, kind, size, modified, attributes, icon key), sorted once, with the visible range computed from the scroll position. This is what keeps a 100,000-file folder smooth.
- **Icon cache.** The canvas already has a rationed, keyed icon cache (`Canvas::app_icon`: a key plus a loader returning a GDI bitmap, a few loads per frame). File icons can reuse it, keyed by extension (or full path for `.exe`, `.lnk`, folders with custom icons). It may be renamed once it isn't only for apps.

## 2. Browse (read-only, the first useful version)

Built as thin vertical slices: each one is usable on its own.

1. **One folder, plain list** (done): open a path from the command line (`filemanager.exe C:\path`), list names with `std::fs`, scroll with the wheel and keyboard. No icons yet.
2. **Details columns.** Name, Date modified, Type, Size. Click a header to sort (folders first); drag column edges to resize.
3. **Selection.** Click, Ctrl+click, Shift+click, arrow keys, type-to-find, Ctrl+A, and a rubber-band rectangle. Selection and focus are springs-animated highlights, like the bar's buttons.
4. **Navigation.** Back / forward / up with history, a breadcrumb address bar (click a segment, or click empty space to type a path), `Alt+Left/Right/Up`, `Backspace`.
5. **Open things.** Enter and double-click: folders navigate, files go to `ShellExecuteEx`. Handle `.lnk` and access-denied cleanly.
6. **Icons and live updates.** Real icons via `IShellItemImageFactory::GetImage` loaded lazily, and the list refreshes itself when the folder changes (`ReadDirectoryChangesW`, or `SHChangeNotifyRegister` for shell-wide changes).
7. **Sidebar.** Pinned folders (reusing the bar's `usage.rs` style of plain-text storage in `%LOCALAPPDATA%\ShellBar\`), drives, This PC, Recycle Bin.
8. **Status bar.** Item count, selected count and total size of the selection.

## 3. Change things

- **Copy, cut, paste, delete, rename, new folder.** Use `IFileOperation`: it gives progress, conflict prompts, long-running operations off the UI thread and the Recycle Bin (`FOF_ALLOWUNDO`, `FOFX_RECYCLEONDELETE`). Inline rename uses the text box from section 1. Check whether Windows' own undo can be reused before building an undo stack of our own.
- **Clipboard** that interoperates with Explorer (`CF_HDROP`, shell data objects), so copy here and paste there works both ways.
- **Drag and drop** inside the window, to and from other apps (`IDropTarget`, `IDropSource`, `DoDragDrop`; shell data objects from `IShellItemArray::BindToHandler`). Drop targets light up in the Neon style.
- **Right-click menu.** First the shell's own menu (`IContextMenu` from the selection, `QueryContextMenu` into an `HMENU`, invoke the picked command), so every installed extension just works. Then, as a polish step, draw it in our theme by walking the `HMENU` (owner-drawn items such as Send To and Open With need `IContextMenu2/3`, and submenus are the awkward part).
- **Properties** via `SHObjectProperties`, and **Open with**, **Send to**, **Compress** come along with the shell menu.

## 4. Make it a pleasure to use

- **Views:** details (section 2), list, and icon grid with real thumbnails (`IShellItemImageFactory` with the thumbnail flags, cached; loaded lazily like icons).
- **Tabs** (Ctrl+T, Ctrl+W, drag to reorder) and a **dual-pane** mode for moving things between two folders.
- **Preview pane** using the shell's preview handlers (`IPreviewHandler`). They host a child window, so the pane is a real child HWND over our Direct2D surface, like the thumbnails on the bar.
- **Search.** Instant filter in the current folder (reuse the bar's `fuzzy.rs` scoring), then folder-wide search through the Windows Search index (`ISearchFolderItemFactory`) with a plain recursive fallback for unindexed places.
- **Command palette** (Ctrl+P or Ctrl+K): every action, ranked with the same fuzzy matcher as the start menu, plus recent and pinned folders. Because every action has a name, this also gives us configurable shortcuts almost for free.
- **Motion:** spring-based scrolling, list changes that slide instead of jumping, a short transition when navigating into a folder. Always cheap: nothing runs while idle, like the bar.
- **Settings and session** in a plain text file next to the bar's: last folders and tabs, sort per folder, view mode, column widths.

## 5. ShellBar integration

- **Single instance and arguments:** `filemanager.exe <path>` opens a new tab in the running window (named mutex plus `WM_COPYDATA`).
- **From the bar:** a FILES entry in the start menu, pinned folders as bar buttons, "open in file manager" in the bar's right-click menu, and dropping files onto a pinned folder.
- **Default folder handler (optional, last):** Windows has no supported switch for replacing Explorer for folders. Managers like Directory Opus do it with registry verbs on `Directory` / `Drive` / `Folder`. If we do it, make it per-user (`HKCU\Software\Classes`), opt-in and one command to undo, the way `install-shell.ps1` and `restore-shell.ps1` work.
- **If ShellBar replaces Explorer one day** (see the bar's roadmap, section 5): the desktop (wallpaper and icons) is just a special folder view, so it can reuse the list and icon grid.

## 6. Hardening

- **Big and slow places:** 100k+ files, network shares and disconnected drives need timeouts and a visible "loading" state, never a frozen window. Set a performance budget (a number of milliseconds to first paint for a huge folder) and measure it.
- **Paths:** long paths (opt in with a `longPathAware` manifest and `\\?\` handling), odd characters, trailing dots and reserved names.
- **Shell extensions run inside our process.** A buggy third-party context-menu or icon handler can crash us. Log it (`%TEMP%\filemanager.log`), and consider running enumeration and icon loading where a crash can be survived.
- **Accessibility:** a custom-drawn UI is invisible to screen readers. Plan a UI Automation provider for the list and the address bar; it is a big job, so decide early how far to go.
- **Tests and CI:** the pure logic modules are unit-tested already (as in the bar). Add a GitHub Actions job on `windows-latest` running `cargo build --workspace`, `cargo clippy --workspace --all-targets` and `cargo test --workspace` on every PR.

## Suggested first three steps

1. Section 2, slice 1 and 2: a plain sortable list of one folder, with the model and render split in place from the start.
2. Section 1 spikes for text input and threading, since slices 4 and 6 depend on them.
3. Section 2, slices 3 to 6: selection, navigation, icons and live updates. After those, it is already a usable read-only browser.
