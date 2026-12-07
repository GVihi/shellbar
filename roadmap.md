# Roadmap

Throughout the entire project we keep the clean, animated cyberpunk theme. Every new surface (popups, flyouts, buttons, transitions) should match it.

## Why the tray comes second

Apps send tray icons by finding the window class `Shell_TrayWnd`, and only one window can own it. While Explorer runs, its taskbar owns it, so we can't receive anything. To test the tray we'd have to stop Explorer or run as the real shell, in the VM with a checkpoint. The start menu has no such limit and works next to Explorer today.

## 1. Start menu (self-contained, no OS hooks needed)

- **App list:** enumerate `shell:AppsFolder`, which covers classic and Store apps. Launch with `ShellExecute` on `shell:AppsFolder\<AppID>`.
- **Search:** type-to-filter with fuzzy matching, plus pinned and recent apps.
- **Power actions:** shutdown, restart, sleep, lock and sign out.
- **Look:** a Direct2D popup in the same style, sliding in with the same spring animation.
- **Win key:** needs a low-level keyboard hook (`WH_KEYBOARD_LL`) so a lone Win press opens ours instead of Windows' own.

## 2. Small wins before the tray

- **Thumbnails on hover** (done): a themed card with a live `DwmRegisterThumbnail` picture and the window title.
- **Minimise animation:** windows can animate toward their button if we answer the `HSHELL_GETMINRECT` shell-hook message.
- **Pinned apps** (done): buttons that launch an app and turn into its window button.
- **Multi-monitor:** one bar per monitor.

## 3. System widgets (before the tray)

Volume, network and battery are mostly not tray icons, and neither are the calendar and notification list. A themed button and flyout for each, with `ms-settings:` links as fallback, covers most of what people look at in that corner of the taskbar without touching `Shell_TrayWnd`.

- **Battery** (done): the BAT chip.
- **Sound / volume** (done): a flyout with a volume slider and mute, from the Core Audio API. Link to `ms-settings:sound`.
- **Network / internet** (done): connection status and Wi-Fi networks, from the network list and WLAN APIs. Link to `ms-settings:network`.
- **Calendar** (done): clicking the clock opens a themed month view. Link to `ms-settings:dateandtime`.
- **Notifications:** a flyout listing recent notifications. Link to `ms-settings:notifications`. Check feasibility first: reading other apps' notifications goes through `UserNotificationListener`, which needs the user's permission and a capability declared in an app manifest, so our unpackaged exe may need package identity. It also needs testing without Explorer.

## 4. Tray

This is the biggest single piece.

- **Host window:** we create `Shell_TrayWnd` and parse the `WM_COPYDATA` messages that `Shell_NotifyIcon` sends.
- **Icon lifecycle:** add, modify and delete icons, then broadcast `TaskbarCreated` so running apps re-add theirs.
- **Clicks:** forward clicks and tooltips back to the owning app.
- **Overflow popup:** hide the less-used icons in a popup.

The messy parts are toast notifications, which Windows shows through Explorer-linked components and may not appear under a replacement shell, and taskbar progress and overlay badges, which use an undocumented protocol.

## 5. Only if we replace Explorer entirely

Explorer also launches your startup apps (the Run registry keys and Startup folder), draws the desktop wallpaper and icons, and is the file manager, so a full replacement means doing those too. Virtual desktop switching exists only as undocumented interfaces that change between Windows builds. I'd skip it until the rest is solid.

There's also a hybrid option: keep Explorer for the desktop and file manager, and hide its taskbar. It's much less work, but Explorer keeps the tray, so we'd lose real tray icons.
