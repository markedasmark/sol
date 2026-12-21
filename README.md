# Sol

Sol is a desktop shell project for the Niri Wayland compositor. It currently consists of two GTK 4 applications:

- **Muon** — the desktop panel, containing a top bar, left-side window rail, and system tray.
- **Tau** — a keyboard-driven application launcher that visually integrates with Muon's layout and color scheme.

> **About the source:** This project was written and revised with OpenAI Codex. Review and verify the code before relying on it or redistributing it.

## Project structure

```text
sol/
├── muon/
│   └── src/
└── tau/
    ├── Cargo.toml
    └── src/
        ├── main.rs
        └── icons/
```

Muon and Tau are independent Cargo projects and can be built separately.

---

## Build and run Muon

### Requirements

- Linux running a Wayland session with Niri.
- Rust and Cargo 1.88 or newer.
- GTK 4, gtk4-layer-shell, and D-Bus (`dbus-1`) development libraries.

The following commands support Muon's runtime integrations:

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

---

## Build and run Tau

### Requirements

- GTK 4 and gtk4-layer-shell development libraries.
- `gio-unix` development libraries.
- Rust and Cargo 1.88 or newer.

Build and launch:

```sh
cd tau
RUSTFLAGS="-C target-feature=-crt-static" cargo build --release
./target/release/muon
```

Tau uses GTK's application information APIs to discover installed desktop applications. It searches:

- `/usr/share/applications`
- `/usr/local/share/applications`
- `~/.local/share/applications`

Hidden and `NoDisplay` applications are excluded.

### Features

- Application discovery through `.desktop` entries.
- Live application filtering.
- Application icons from the system icon theme.
- Keyboard navigation through the application list.
- Application launching through GIO.
- Layer-shell integration with the Wayland compositor.
- Slide-in panel animation.
- Shared colors with Muon through `~/.config/sol/colors.css`.

Tau occupies approximately 20% of the screen width and opens below Muon's top bar, offset from its left-side rail.

### Controls

| Key | Action |
| --- | --- |
| Type | Filter applications. |
| Up / Down | Navigate the application list. |
| Enter | Launch the selected application. |
| Escape | Close Tau. |

---

## What Muon does

- **Top bar:** buttons for workspaces 1–5, a centered local clock, volume level, CPU and memory usage, battery status when a battery is detected, and a notification test button.
- **Window rail:** application icons for up to 16 open windows. Click an icon to focus its window; hover to see its title.
- **System tray:** hosts StatusNotifier items, including AppIndicator applications, over the session D-Bus. Tray icons appear when the rail is hovered; the tray expands upward while its arrow rotates 180 degrees, with 600 ms ease-in-out animations.
- **Niri integration:** updates workspace and window state from Niri's event stream.
- **Icons and colors:** bundled symbolic Material icons are tinted with GTK CSS. Application icons use the system icon theme.

CPU and memory readings come from Linux `/proc`. The battery indicator appears when a power supply with a capacity value is available under `/sys/class/power_supply`.

### Muon controls

| Control | Action |
| --- | --- |
| Workspace button | Focus that workspace (1–5). |
| Window icon in the rail | Focus that window. |
| Tray icon | Activate the indicator; menu-only indicators open their menu. |
| Right-click tray icon | Open the indicator menu. |
| Tray menu × or Escape | Close the menu. |
| Middle-click tray icon | Send the indicator's secondary-activate action. |
| Scroll over tray icon | Forward scrolling to the indicator. |
| Left-click volume | Open `wiremix` in Alacritty. |
| Right-click volume | Toggle mute on the default audio sink with `wpctl`. |
| Scroll over volume | Raise or lower volume in 5% steps. |
| Notification icon | Send the test notification `dummy notification test`. |

The tray drawer opens while the pointer is over the rail's tray area and collapses when it leaves. Indicator menus open in a borderless overlay 8 px to the right of the rail and 8 px above the screen bottom. AppIndicator applications need to publish a StatusNotifier item on the session bus to appear.

---

## Colors

Both Muon and Tau can use the shared GTK CSS file:

```text
~/.config/sol/colors.css
```

Muon checks for changes while it runs. Tau reads the file when it starts.

You can define the following palette colors; omitted definitions use built-in defaults:

```css
@define-color window_bg_color #131314;
@define-color window_fg_color #e4e2e3;
@define-color accent_color #b9c8db;
@define-color secondary_color #f9e2af;
@define-color tertiary_color #bbe8c1;
```

---

## Current scope

| Component | Status | Description |
| --- | --- | --- |
| Muon | Implemented | Panel, window rail, system tray, and system integrations. |
| Tau | Implemented | Application launcher with search and keyboard navigation. |
| Boson | Planned | Notification center. |

Muon and Tau are separate applications rather than a single monolithic desktop shell. They are designed to work together within a Niri session.

Muon currently provides a notification test button, not a full notification center. That functionality is reserved for Boson.
