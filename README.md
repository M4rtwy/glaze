# Glaze

A macOS-style desktop overlay for Windows, written in Rust (Win32 + Direct2D). It runs in the background as a desktop layer, not as a regular window.

Status: early version with a menu bar and a dock. No background blur, island or widgets yet.

## Planned

- Top menu bar and dock
- Center island with media controls
- Desktop widgets (snow globe, focus timer)
- Liquid Glass look based on macOS Golden Gate

## Build

```
cargo build --release
```

Apple fonts and icons are not included in this repository. Optional PNG icons are read from `Documents/glaze-zasoby/icons` (`finder.png`, `launchpad.png`, `settings.png`, `trash.png`).

## Usage

- `glaze` starts the overlay and hides the Windows taskbar.
- Quit with `Ctrl+Alt+Q` or by clicking the logo in the menu bar. The taskbar comes back.
- `glaze --restore` brings the taskbar back if the app was killed.
- `glaze --render preview.png` draws the bar and dock to a file without opening windows.
