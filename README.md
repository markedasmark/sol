# Sol

> **AI-CODED PROJECT:** Sol's software was written and iteratively revised with OpenAI Codex. The source is AI-generated; review it before relying on or redistributing it.

Sol is the desktop shell as a whole, composed of three components:

- **Muon** — the GTK4 bar for the Niri Wayland compositor. This is the implemented component.
- **Tau** — the app launcher. Unfinished.
- **Boson** — notifications. Unfinished.

The current build contains Muon; Tau and Boson are planned components, not working features.

## Build and run Muon

Install Rust/Cargo, GTK4, gtk4-layer-shell, and Niri. Runtime integrations use `wpctl`, `notify-send`, and `wiremix`.

From the Sol project root, run:

```sh
cd muon
RUSTFLAGS="-C target-feature=-crt-static" cargo build --release
./target/release/muon
```

The binary links to system GTK and other shared libraries, which must be installed when running it. Muon reads palette colors from `~/.config/mrk3/colors.css`.

## Current Muon features

- Workspaces 1–5, a centered clock, volume controls, CPU and memory readings, battery status, and a notification test button.
- A left rail with each open window's desktop icon and a tray placeholder.
- Niri event-stream updates for workspace and window changes.
- Symbolic Material SVGs tinted through GTK CSS; application icons retain their normal icon-theme appearance.

The notification button sends `dummy notification test`. The tray reserves space, but status notifier hosting is not implemented.
