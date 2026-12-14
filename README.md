# overlay

Up to 5 transparent, always-on-top, click-through browser sources.
Uses the OS webview (WebView2 on Windows). No bundled Chromium.

## Build
    cargo build --release
Binary: `target/release/overlay(.exe)`

## Config
`overlays.txt`, one line per source (max 5):

    # url x y width height [opacity 0.1-1] [zoom 0.25-5]
    https://streamlabs.com/alert-box/v3/XXXX 0 0 800 600
    https://www.example.com/chat 1500 200 400 700 0.8 1.25

Run `overlay` (reads `./overlays.txt`) or `overlay path/to/file.txt`.

## Hotkeys
| Keys | Action |
|---|---|
| Ctrl+Alt+H | hide / show all |
| Ctrl+Alt+E | edit mode: borders on, drag/resize. Press again to lock and save to the config |
| Ctrl+Alt+Up / Down | (edit mode) opacity of last clicked source |
| Ctrl+Alt+= / - | (edit mode) zoom of last clicked source |

Quit: close the console window or press Ctrl+C.
Note: saving rewrites the config file (your comments are replaced).
