# Sol

Sol is a desktop shell project for the Niri Wayland compositor. Its current implementation, **Muon**, is a GTK 4 panel with a top bar and a left-side window rail.

> **About the source:** This project was written and revised with OpenAI Codex. Review and verify the code before relying on it or redistributing it.

## Build and run Muon

### Requirements

- Linux running a Wayland session with Niri.
- Rust and Cargo. The crate uses the Rust 2024 edition, which requires Rust 1.85 or newer.
- GTK 4 and gtk4-layer-shell development libraries. Install the packages for your distribution; package names vary.

These commands support Muon's runtime integrations and must be available in `PATH` for those integrations to work:

| Command | Used for |
| --- | --- |
| `niri` | Workspace and window data, plus focus actions. |
| `wpctl` | Volume display, volume changes, and mute. |
| `notify-send` | The notification test button. |
| `alacritty` and `wiremix` | Opening the Wiremix mixer from the volume control. |

Build and launch from the project root:

```sh
cd muon
RUSTFLAGS="-C target-feature=-crt-static" cargo build --release
./target/release/muon
```

Launch Muon from an active Niri session so it can connect to Niri's IPC and create its layer-shell surfaces.
The built binary links against GTK and other system libraries, which must remain installed at runtime.

## What Muon does

- **Top bar:** buttons for workspaces 1–5, a centered local clock, volume level, CPU and memory usage, battery status when a battery is detected, and a notification test button.
- **Window rail:** application icons for up to 16 open windows. Click an icon to focus its window; hover to see its title.
- **Niri integration:** updates workspace and window state from Niri's event stream.
- **Icons and colors:** bundled symbolic Material icons are tinted with GTK CSS. Application icons use the system icon theme.

CPU and memory readings come from Linux `/proc`. The battery indicator appears when a power supply with a capacity value is available under `/sys/class/power_supply`.

### Controls

| Control | Action |
| --- | --- |
| Workspace button | Focus that workspace (1–5). |
| Window icon in the rail | Focus that window. |
| Left-click volume | Open `wiremix` in Alacritty. |
| Right-click volume | Toggle mute on the default audio sink with `wpctl`. |
| Scroll over volume | Raise or lower volume in 5% steps. |
| Notification icon | Send the test notification `dummy notification test`. |

The rail's tray area is only a placeholder: hovering over it reveals an indicator, but status notifier hosting is not implemented.

## Colors

Muon optionally reads GTK CSS from `~/.config/mrk3/colors.css` and checks for changes while it runs. You can define any of these palette colors; omitted definitions use Muon's built-in defaults:

```css
@define-color window_bg_color #131314;
@define-color window_fg_color #e4e2e3;
@define-color accent_color #b9c8db;
@define-color secondary_color #f9e2af;
@define-color tertiary_color #bbe8c1;
```

## Current scope

Muon is the only implemented Sol component. **Tau** (an app launcher) and **Boson** (notifications) are planned. Muon's notification button sends a fixed test message; it is not a notification center. The tray does not host status icons.
