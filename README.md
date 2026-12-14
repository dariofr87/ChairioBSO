# ChairioBSO

Up to 5 transparent, always-on-top, click-through browser sources (alerts, chat, widgets).
Uses the browser engine already in Windows (WebView2), so it stays light.

## Get it
Download `overlay.exe` from the latest **Release** and run it. No install.

## Use
- A tray icon appears in the taskbar (bottom right, maybe under the `^` arrow).
- **Left-click** the icon: Settings.
- **Right-click** the icon: Settings, Hide/Show overlays, Move/resize overlays, Quit.
- **Ctrl+Alt+H** (change it in Settings): hide/show overlays.

In Settings, add a source, paste its URL and press Enter. X, Y, width, height, opacity and zoom apply live.
"Move / resize with mouse" gives every source a frame so you can drag it; click it again to lock.
"Start with Windows" launches it at login with overlays hidden; press the hotkey to show them.

Settings are saved to `%APPDATA%\ChairioBSO\overlays.txt`.

## Build
    cargo build --release
Creating a GitHub Release builds the exe and attaches it automatically.
