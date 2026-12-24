use gtk::{gdk, gio, glib, pango, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::Value;
mod tray;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TOP_H: i32 = 32;
const RAIL_W: i32 = 42;
const MAX_TITLE_CHARS: usize = 32;
const FADE_START_CHAR: usize = 26;

const DEFAULT_COLORS: &str = "\
@define-color window_bg_color #131314;
@define-color window_fg_color #e4e2e3;
@define-color accent_color #b9c8db;
@define-color secondary_color #f9e2af;
@define-color tertiary_color #bbe8c1;";

const BASE_STYLESHEET: &str = "
* { font-family: 'GoMono Nerd Font Propo', monospace; font-size: 13px; color: @window_fg_color; border-radius: 0; min-height: 0; }
.bar-icon { color: @window_fg_color; }
window, .bar-root { background: @window_bg_color; }
.module { padding: 0 6px; }
.top-row .module { transition: all 150ms cubic-bezier(0.16, 1, 0.3, 1); }
button { background: transparent; border: 1px solid transparent; box-shadow: none; padding: 0 6px; transition: all 150ms cubic-bezier(0.16, 1, 0.3, 1); }
.top-row .module:hover { border-top: 1px solid @tertiary_color; box-shadow: inset 2px 14px 13px -20px alpha(@tertiary_color, 0.7); }
.top-row button.search { background: @window_fg_color; }
.top-row button.search .bar-icon { color: @window_bg_color; }
.active { color: @window_fg_color; }
.occupied { opacity: 1; }
.empty { opacity: 0.5; }
.rail .workspace { min-width: 40px; min-height: 36px; padding: 0; border-left: 1px solid transparent; }
.rail .workspace.active, .rail .workspace:hover { border-left: 1px solid @tertiary_color; box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7); }
.rail .workspace-new { min-width: 40px; min-height: 36px; padding: 0; opacity: 0.7; }
.rail .workspace-new:hover { opacity: 1; border-left: 1px solid @tertiary_color; box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7); }
.top-tasks { padding: 0; }
.top-row .task-item { min-height: 30px; padding: 0 4px; margin: 0; border-top: 1px solid transparent; opacity: 1; transition: opacity 300ms linear, border-color 150ms cubic-bezier(0.16, 1, 0.3, 1), box-shadow 150ms cubic-bezier(0.16, 1, 0.3, 1); }
.top-row .task-item.fade-in { opacity: 0; }
.top-row .task-item.active, .top-row .task-item:hover { border-top: 1px solid @tertiary_color; box-shadow: inset 2px 14px 13px -20px alpha(@tertiary_color, 0.7); }
.top-row .task-item.fullscreen { border-top: 1px solid @secondary_color; box-shadow: inset 2px 14px 13px -20px alpha(@secondary_color, 0.7); }
.top-row .task-focus { padding: 0 2px; border: none; background: transparent; }
.top-row .task-title { font-size: 12px; padding: 0 2px; }
.top-row .task-close { padding: 0 2px; min-width: 14px; min-height: 16px; border: none; background: transparent; opacity: 0.7; }
.top-row .task-close:hover { opacity: 1; color: @secondary_color; }
.vertical-clock { padding: 4px 0; }
.vertical-clock-part { font-size: 12px; line-height: 1.05; font-weight: 600; padding: 1px 0; }
.notifications { padding: 0; margin: 0; }
.top-right .module { padding: 0 6px; }
.top-right .notifications { padding: 0; }
.rail button.tray-toggle:hover { border-top: 1px solid @tertiary_color; box-shadow: inset 2px 14px 13px -20px alpha(@tertiary_color, 0.7); }
.tray-layer-window { background: transparent; border: none; box-shadow: none; }
popover { background: @window_bg_color; border: none; box-shadow: none; }
.tray-menu { background: alpha(@window_bg_color, 0.94); border: none; box-shadow: none; padding: 0; }
.tray-menu-item { min-width: 180px; min-height: 30px; padding: 4px 8px; font-size: 16px; border: none; box-shadow: none; }
.tray-menu-item:focus, .tray-menu-close:focus { outline-style: none; border: none; box-shadow: none; }
.tray-menu-close { min-width: 28px; min-height: 28px; padding: 0; }
";

#[derive(Clone)]
struct WindowEntry {
    id: i64,
    title: String,
    app_id: String,
    workspace_id: Option<i64>,
    focused: bool,
    maximized: bool,
    fullscreen: bool,
    layout_pos: Option<(usize, usize)>,
}

fn spawn_detached(program: &str, args: &[&str]) {
    let _ = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn colors_path() -> Option<String> {
    std::env::var_os("HOME")
        .map(|home| format!("{}/.config/sol/colors.css", home.to_string_lossy()))
}

fn colors_css() -> String {
    colors_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default()
}

fn command(args: &[&str]) -> String {
    let Some((prog, rest)) = args.split_first() else {
        return String::new();
    };
    Command::new(prog)
        .args(rest)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
            let trimmed_len = s.trim_end_matches(&['\r', '\n', ' ', '\t'][..]).len();
            s.truncate(trimmed_len);
            s
        })
        .unwrap_or_default()
}

fn niri_json(what: &str) -> Value {
    let raw = command(&["niri", "msg", "--json", what]);
    if raw.is_empty() {
        return Value::Null;
    }
    serde_json::from_str(&raw).unwrap_or(Value::Null)
}

fn layout_pos_in_scrolling(item: &Value) -> Option<(usize, usize)> {
    let arr = item["layout"]["pos_in_scrolling_layout"].as_array()?;
    let col = arr.first()?.as_u64()? as usize;
    let row = arr.get(1)?.as_u64()? as usize;
    Some((col, row))
}

fn is_fullscreen_window(
    item: &Value,
    workspaces: &[(i64, i64, bool, String)],
    outputs: &Value,
) -> bool {
    if let Some(value) = item["is_fullscreen"].as_bool() {
        return value;
    }

    let Some(workspace_id) = item["workspace_id"].as_i64() else {
        return false;
    };

    let Some(output_name) = workspaces
        .iter()
        .find(|ws| ws.0 == workspace_id)
        .map(|ws| ws.3.as_str())
    else {
        return false;
    };

    let output = &outputs[output_name]["logical"];
    let (Some(width), Some(height)) = (output["width"].as_f64(), output["height"].as_f64()) else {
        return false;
    };

    let Some(tile_size) = item["layout"]["tile_size"].as_array() else {
        return false;
    };

    tile_size
        .first()
        .and_then(Value::as_f64)
        .is_some_and(|w| w >= width - 1.0)
        && tile_size
            .get(1)
            .and_then(Value::as_f64)
            .is_some_and(|h| h >= height - 1.0)
}

fn format_window_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len().min(MAX_TITLE_CHARS + 4));
    let mut count = 0usize;

    for ch in title.chars() {
        let mapped = if ch == '\n' || ch == '\r' { ' ' } else { ch };
        if count == MAX_TITLE_CHARS {
            out.push_str("...");
            return out;
        }
        out.push(mapped);
        count += 1;
    }

    out
}

fn title_fade_attrs(text: &str) -> pango::AttrList {
    let attrs = pango::AttrList::new();
    let total_chars = text.chars().count();

    if total_chars > FADE_START_CHAR {
        let mut byte_offsets = Vec::with_capacity(total_chars + 1);
        for (idx, _) in text.char_indices() {
            byte_offsets.push(idx);
        }
        byte_offsets.push(text.len());

        let span = (total_chars - FADE_START_CHAR).max(1) as f64;
        for char_idx in FADE_START_CHAR..total_chars {
            let start_byte = byte_offsets[char_idx] as u32;
            let end_byte = byte_offsets[char_idx + 1] as u32;
            let progress = (char_idx - FADE_START_CHAR + 1) as f64 / span;
            let alpha = ((1.0 - progress * 0.72).clamp(0.28, 1.0) * 65535.0) as u16;

            let mut attr = pango::AttrInt::new_foreground_alpha(alpha);
            attr.set_start_index(start_byte);
            attr.set_end_index(end_byte);
            attrs.insert(attr);
        }
    }

    attrs
}

struct AppIcons {
    theme: gtk::IconTheme,
    desktop: HashMap<String, String>,
    cache: HashMap<String, String>,
}

impl AppIcons {
    fn new() -> Option<Self> {
        let display = gdk::Display::default()?;
        let theme = gtk::IconTheme::for_display(&display);
        let mut desktop = HashMap::new();

        for dir in ["/usr/share/applications", "/usr/local/share/applications"] {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "desktop") {
                    continue;
                }
                let Some(stem) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_ascii_lowercase)
                else {
                    continue;
                };
                let Ok(contents) = fs::read_to_string(&path) else {
                    continue;
                };

                let mut in_entry = false;
                for line in contents.lines() {
                    let trimmed = line.trim();
                    if trimmed.starts_with('[') {
                        in_entry = trimmed == "[Desktop Entry]";
                        continue;
                    }
                    if in_entry {
                        if let Some(value) = trimmed.strip_prefix("Icon=") {
                            let icon = value.trim();
                            if !icon.is_empty() {
                                desktop.insert(stem, icon.to_string());
                            }
                            break;
                        }
                    }
                }
            }
        }

        Some(Self {
            theme,
            desktop,
            cache: HashMap::new(),
        })
    }

    fn name(&mut self, app_id: &str) -> String {
        if let Some(name) = self.cache.get(app_id) {
            return name.clone();
        }

        let lower = app_id.to_ascii_lowercase();
        let resolved = self
            .desktop
            .get(&lower)
            .filter(|name| self.theme.has_icon(name))
            .cloned()
            .or_else(|| {
                if self.theme.has_icon(app_id) {
                    Some(app_id.to_string())
                } else if self.theme.has_icon(&lower) {
                    Some(lower)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "application-x-executable-symbolic".to_string());

        self.cache.insert(app_id.to_string(), resolved.clone());
        resolved
    }
}

fn screen_geometry() -> Option<(i32, i32)> {
    let display = gdk::Display::default()?;
    let monitor = display
        .monitors()
        .item(0)?
        .downcast::<gdk::Monitor>()
        .ok()?;
    let geometry = monitor.geometry();
    Some((geometry.width(), geometry.height()))
}

fn material_icon(name: &str) -> gtk::Image {
    let mut icon_name = String::with_capacity(name.len() + 9);
    icon_name.push_str(name);
    icon_name.push_str("-symbolic");
    let image = gtk::Image::from_icon_name(&icon_name);
    image.add_css_class("bar-icon");
    image.set_pixel_size(16);
    image
}

fn set_material_icon(image: &gtk::Image, name: &str) {
    let mut icon_name = String::with_capacity(name.len() + 9);
    icon_name.push_str(name);
    icon_name.push_str("-symbolic");
    image.set_icon_name(Some(&icon_name));
}

fn button(text: &str, css: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("module");
    if !css.is_empty() {
        b.add_css_class(css);
    }
    b
}

fn icon_button(name: &str, css: &str) -> gtk::Button {
    let b = button("", css);
    b.set_child(Some(&material_icon(name)));
    b
}

fn style(user_colors: &str, provider: &gtk::CssProvider) {
    let mut css = String::with_capacity(DEFAULT_COLORS.len() + user_colors.len() + BASE_STYLESHEET.len() + 64);

    for definition in DEFAULT_COLORS.lines() {
        let Some(name) = definition.split_whitespace().nth(1) else {
            continue;
        };
        let has_override = user_colors.lines().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("@define-color ")
                && trimmed[14..].split_whitespace().next() == Some(name)
        });
        if !has_override {
            css.push_str(definition);
            css.push('\n');
        }
    }

    css.push_str(user_colors);
    css.push('\n');
    css.push_str(BASE_STYLESHEET);

    provider.load_from_data(&css);
}

fn layer_window(window: &gtk::ApplicationWindow, name: &str) {
    window.set_title(Some(name));
    window.set_decorated(false);
    window.set_resizable(false);
    window.init_layer_shell();
    window.set_layer(Layer::Top);
    window.set_keyboard_mode(KeyboardMode::None);
    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Left, true);
}

fn read_cpu_usage(prev: &mut Option<(u64, u64)>) -> Option<u32> {
    let content = fs::read_to_string("/proc/stat").ok()?;
    let line = content.lines().next()?;
    let mut parts = line.split_whitespace();
    if parts.next()? != "cpu" {
        return None;
    }

    let vals: Vec<u64> = parts.filter_map(|v| v.parse::<u64>().ok()).collect();
    if vals.len() < 4 {
        return None;
    }

    let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
    let total: u64 = vals.iter().sum();

    let result = if let Some((prev_total, prev_idle)) = *prev {
        let d_total = total.saturating_sub(prev_total);
        let d_idle = idle.saturating_sub(prev_idle);
        if d_total > 0 {
            Some((((d_total - d_idle) as f64 / d_total as f64) * 100.0).round() as u32)
        } else {
            Some(0)
        }
    } else {
        None
    };

    *prev = Some((total, idle));
    result
}

fn read_mem_usage() -> Option<u32> {
    let content = fs::read_to_string("/proc/meminfo").ok()?;
    let mut total_kb = None;
    let mut avail_kb = None;

    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest.split_whitespace().next()?.parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest.split_whitespace().next()?.parse::<u64>().ok();
        }
        if total_kb.is_some() && avail_kb.is_some() {
            break;
        }
    }

    let (total, avail) = (total_kb?, avail_kb?);
    if total == 0 {
        return None;
    }
    let used = total.saturating_sub(avail);
    Some(((used as f64 / total as f64) * 100.0).round() as u32)
}

fn read_battery_status() -> Option<(u32, bool)> {
    let base = "/sys/class/power_supply";
    let entries = fs::read_dir(base).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let cap_str = fs::read_to_string(path.join("capacity")).ok()?;
        let cap = cap_str.trim().parse::<u32>().ok()?.min(100);
        let status = fs::read_to_string(path.join("status")).unwrap_or_default();
        let charging = matches!(status.trim(), "Charging" | "Full");
        return Some((cap, charging));
    }
    None
}

fn battery_icon_name(cap: u32, charging: bool) -> &'static str {
    if charging {
        "battery_charging_full"
    } else if cap >= 90 {
        "battery_full"
    } else if cap >= 60 {
        "battery_6_bar"
    } else if cap >= 40 {
        "battery_4_bar"
    } else if cap >= 20 {
        "battery_2_bar"
    } else {
        "battery_alert"
    }
}

fn main() {
    let app = gtk::Application::new(Some("org.sol.muon"), gio::ApplicationFlags::NON_UNIQUE);
    app.connect_activate(build);
    app.run();
}

fn build(app: &gtk::Application) {
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display)
            .add_search_path(format!("{}/src/icons", env!("CARGO_MANIFEST_DIR")));
    }

    let mut loaded_colors = colors_css();
    let css_provider = gtk::CssProvider::new();
    style(&loaded_colors, &css_provider);

    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let top = gtk::ApplicationWindow::new(app);
    layer_window(&top, "Muon top bar");

    let (screen_width, screen_height) = screen_geometry().unwrap_or((-1, -1));
    top.set_default_size(screen_width, TOP_H);
    top.set_anchor(Edge::Right, true);
    top.set_exclusive_zone(TOP_H);

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.add_css_class("bar-root");
    row.add_css_class("top-row");
    row.set_size_request(-1, TOP_H);
    top.set_child(Some(&row));

    let search = icon_button("search", "task");
    search.add_css_class("search");
    search.set_size_request(RAIL_W, TOP_H);
    search.set_tooltip_text(Some("Search"));
    search.connect_clicked(|_| spawn_detached("tau", &[]));
    row.append(&search);

    let tasks = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tasks.add_css_class("top-tasks");
    tasks.set_hexpand(true);
    row.append(&tasks);

    let right = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    right.add_css_class("top-right");
    row.append(&right);

    let volume = button("", "volume");
    let volume_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let volume_icon = material_icon("volume_up");
    let volume_value = gtk::Label::new(Some("--%"));
    volume_row.append(&volume_icon);
    volume_row.append(&volume_value);
    volume.set_child(Some(&volume_row));
    right.append(&volume);

    let cpu_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    cpu_row.add_css_class("module");
    let cpu_icon = material_icon("developer_board");
    cpu_row.append(&cpu_icon);
    let cpu = gtk::Label::new(Some("--%"));
    cpu_row.append(&cpu);
    right.append(&cpu_row);

    let mem_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    mem_row.add_css_class("module");
    let mem_icon = material_icon("memory");
    mem_row.append(&mem_icon);
    let mem = gtk::Label::new(Some("--%"));
    mem_row.append(&mem);
    right.append(&mem_row);

    let battery_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let battery_icon = material_icon("battery_full");
    let battery = gtk::Label::new(Some(""));
    battery_row.add_css_class("module");
    battery_row.append(&battery_icon);
    battery_row.append(&battery);
    right.append(&battery_row);
    battery_row.set_visible(false);

    let notify_icon = material_icon("notifications");
    let notify = button("", "notifications");
    notify.set_child(Some(&notify_icon));
    right.append(&notify);

    let right_pad = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    right_pad.set_size_request(6, -1);
    right.append(&right_pad);

    notify.connect_clicked(|_| {
        spawn_detached("notify-send", &["dummy notification test"]);
    });

    let vclick = gtk::GestureClick::new();
    vclick.set_button(3);
    vclick.connect_released(|_, _, _, _| {
        spawn_detached("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
    });
    volume.add_controller(vclick);

    let left = gtk::GestureClick::new();
    left.set_button(1);
    left.connect_released(|_, _, _, _| {
        spawn_detached("alacritty", &["--class=Wiremix", "-e", "wiremix"]);
    });
    volume.add_controller(left);

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.connect_scroll(|_, _, dy| {
        let step = if dy < 0.0 { "5%+" } else { "5%-" };
        spawn_detached("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", step]);
        glib::Propagation::Stop
    });
    volume.add_controller(scroll);

    let rail = gtk::ApplicationWindow::new(app);
    layer_window(&rail, "Muon side rail");
    rail.set_default_size(RAIL_W, screen_height.saturating_sub(TOP_H));
    rail.set_anchor(Edge::Bottom, true);
    rail.set_anchor(Edge::Right, false);
    rail.set_exclusive_zone(RAIL_W);

    let col = gtk::Box::new(gtk::Orientation::Vertical, 0);
    col.add_css_class("bar-root");
    col.add_css_class("rail");
    rail.set_child(Some(&col));

    let wsbox = gtk::Box::new(gtk::Orientation::Vertical, 0);
    wsbox.set_vexpand(true);
    col.append(&wsbox);

    let clock_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    clock_box.add_css_class("vertical-clock");
    clock_box.set_halign(gtk::Align::Fill);
    let clock_hh = gtk::Label::new(Some("--"));
    clock_hh.add_css_class("vertical-clock-part");
    clock_hh.set_halign(gtk::Align::Center);
    let clock_mm = gtk::Label::new(Some("--"));
    clock_mm.add_css_class("vertical-clock-part");
    clock_mm.set_halign(gtk::Align::Center);
    clock_box.append(&clock_hh);
    clock_box.append(&clock_mm);
    col.append(&clock_box);

    let tray_area = tray::build(app, RAIL_W, screen_height);
    col.append(&tray_area);

    let (updates_tx, updates_rx) = mpsc::channel::<u8>();

    thread::spawn(move || {
        let Ok(mut child) = Command::new("niri")
            .args(["msg", "event-stream"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };

        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let mut mask = 0u8;

                if line.starts_with("Workspace ") || line.starts_with("Workspaces changed:") {
                    mask |= 1;
                }

                if line.starts_with("Windows changed:")
                    || line.starts_with("Window opened or changed:")
                    || line.starts_with("Window closed:")
                    || line.starts_with("Window focus changed:")
                    || line.starts_with("Window layouts changed:")
                {
                    mask |= 2;
                }

                if mask != 0 && updates_tx.send(mask).is_err() {
                    break;
                }
            }
        }

        let _ = child.kill();
        let _ = child.wait();
    });

    {
        let wsbox = wsbox.clone();
        let tasks = tasks.clone();
        let mut icons = AppIcons::new();
        let mut ws: Vec<(i64, i64, bool, String)> = Vec::new();
        let mut win: Vec<WindowEntry> = Vec::new();
        let mut cached_outputs = Value::Null;
        let task_items: Rc<RefCell<HashMap<i64, gtk::Box>>> = Rc::new(RefCell::new(HashMap::new()));
        let ws_buttons: Rc<RefCell<HashMap<i64, gtk::Button>>> = Rc::new(RefCell::new(HashMap::new()));

        let mut refresh = move |mask: u8| {
            if mask & 1 != 0 {
                let w = niri_json("workspaces");
                if let Some(a) = w.as_array() {
                    ws.clear();
                    for item in a {
                        if let (Some(id), Some(idx)) =
                            (item["id"].as_i64(), item["idx"].as_i64())
                        {
                            ws.push((
                                id,
                                idx,
                                item["is_focused"].as_bool().unwrap_or(false),
                                item["output"].as_str().unwrap_or("").to_string(),
                            ));
                        }
                    }
                }
            }

            if mask & 2 != 0 {
                let wins = niri_json("windows");
                if cached_outputs.is_null() {
                    cached_outputs = niri_json("outputs");
                }
                if let Some(a) = wins.as_array() {
                    win.clear();
                    for item in a {
                        if let (Some(id), Some(title)) =
                            (item["id"].as_i64(), item["title"].as_str())
                        {
                            win.push(WindowEntry {
                                id,
                                title: title.to_string(),
                                app_id: item["app_id"].as_str().unwrap_or("").to_string(),
                                workspace_id: item["workspace_id"].as_i64(),
                                focused: item["is_focused"].as_bool().unwrap_or(false),
                                maximized: false,
                                fullscreen: is_fullscreen_window(item, &ws, &cached_outputs),
                                layout_pos: layout_pos_in_scrolling(item),
                            });
                        }
                    }
                }
            }

            let mut existing_ws: Vec<_> = ws
                .iter()
                .filter(|x| win.iter().any(|w| w.workspace_id == Some(x.0)))
                .cloned()
                .collect();
            existing_ws.sort_by_key(|x| x.1);

            let mut ws_map = ws_buttons.borrow_mut();
            let active_ws_ids: HashSet<i64> = existing_ws.iter().map(|x| x.0).collect();

            let stale_ws: Vec<i64> = ws_map
                .keys()
                .copied()
                .filter(|id| !active_ws_ids.contains(id))
                .collect();
            for id in stale_ws {
                if let Some(btn) = ws_map.remove(&id) {
                    wsbox.remove(&btn);
                }
            }

            // Ensure trailing "new workspace" button stays at the end if present
            let mut new_ws_opt: Option<gtk::Button> = None;
            let mut child_cur = wsbox.first_child();
            while let Some(c) = child_cur {
                child_cur = c.next_sibling();
                if c.has_css_class("workspace-new") {
                    if let Ok(b) = c.downcast::<gtk::Button>() {
                        new_ws_opt = Some(b);
                    }
                }
            }

            for (ws_id, idx, active, _output) in &existing_ws {
                let icon_name = if *active { "favorite_fill1" } else { "favorite" };
                let state_class = if *active { "active" } else { "occupied" };
                let other_class = if *active { "occupied" } else { "active" };

                if let Some(existing_btn) = ws_map.get(ws_id) {
                    existing_btn.remove_css_class(other_class);
                    existing_btn.add_css_class(state_class);
                    if let Some(img) = existing_btn.child().and_then(|c| c.downcast::<gtk::Image>().ok()) {
                        set_material_icon(&img, icon_name);
                    }
                } else {
                    let b = icon_button(icon_name, state_class);
                    b.add_css_class("workspace");
                    b.set_size_request(RAIL_W, 36);
                    b.set_tooltip_text(Some(&format!("Workspace {idx}")));
                    let n = *idx;
                    b.connect_clicked(move |_| {
                        spawn_detached(
                            "niri",
                            &["msg", "action", "focus-workspace", &n.to_string()],
                        );
                    });
                    wsbox.append(&b);
                    ws_map.insert(*ws_id, b);
                }
            }

            let new_ws_btn = new_ws_opt.unwrap_or_else(|| {
                let b = icon_button("heart_plus", "workspace-new");
                b.set_size_request(RAIL_W, 36);
                b.set_tooltip_text(Some("New workspace"));
                b.connect_clicked(|_| {
                    spawn_detached("niri", &["msg", "action", "focus-workspace-down"]);
                });
                wsbox.append(&b);
                b
            });
            wsbox.reorder_child_after(&new_ws_btn, wsbox.last_child().as_ref());

            let active_ws_id = ws.iter().find(|x| x.2).map(|x| x.0);
            let mut shown: Vec<_> = win
                .iter()
                .filter(|w| active_ws_id.is_some_and(|ws_id| w.workspace_id == Some(ws_id)))
                .cloned()
                .collect();
            shown.sort_by_key(|w| {
                let (col, row) = w.layout_pos.unwrap_or((usize::MAX, usize::MAX));
                (col, row, w.id)
            });
            let shown: Vec<_> = shown.into_iter().take(12).collect();

            let shown_ids: HashSet<i64> = shown.iter().map(|w| w.id).collect();
            let mut items_map = task_items.borrow_mut();

            let gone_ids: Vec<i64> = items_map
                .keys()
                .copied()
                .filter(|id| !shown_ids.contains(id))
                .collect();
            for gone_id in gone_ids {
                if let Some(old_box) = items_map.remove(&gone_id) {
                    tasks.remove(&old_box);
                }
            }

            for w in shown {
                let WindowEntry {
                    id,
                    title,
                    app_id,
                    workspace_id: _,
                    focused,
                    maximized,
                    fullscreen,
                    layout_pos: _,
                } = w;
                let display_title = format_window_title(&title);

                let item_box = if let Some(existing_box) = items_map.get(&id) {
                    let b = existing_box.clone();
                    for css_class in ["active", "maximized", "fullscreen"] {
                        b.remove_css_class(css_class);
                    }
                    if focused {
                        b.add_css_class("active");
                    }
                    if maximized {
                        b.add_css_class("maximized");
                    }
                    if fullscreen {
                        b.add_css_class("fullscreen");
                    }
                    if let Some(focus_btn) = b
                        .first_child()
                        .and_then(|c| c.downcast::<gtk::Button>().ok())
                    {
                        focus_btn.set_tooltip_text(Some(&title));
                        if let Some(content) =
                            focus_btn.child().and_then(|c| c.downcast::<gtk::Box>().ok())
                        {
                            let mut child_opt = content.first_child();
                            while let Some(child) = child_opt {
                                if let Ok(label) = child.clone().downcast::<gtk::Label>() {
                                    if label.label().as_str() != display_title {
                                        label.set_label(&display_title);
                                        label.set_attributes(Some(&title_fade_attrs(&display_title)));
                                    }
                                }
                                child_opt = child.next_sibling();
                            }
                        }
                    }
                    tasks.reorder_child_after(&b, tasks.last_child().as_ref());
                    b
                } else {
                    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                    b.add_css_class("task-item");
                    b.add_css_class("fade-in");
                    b.set_size_request(-1, 30);
                    b.set_valign(gtk::Align::Center);

                    if focused {
                        b.add_css_class("active");
                    }
                    if maximized {
                        b.add_css_class("maximized");
                    }
                    if fullscreen {
                        b.add_css_class("fullscreen");
                    }

                    let focus_btn = gtk::Button::new();
                    focus_btn.add_css_class("task-focus");
                    focus_btn.set_tooltip_text(Some(&title));

                    let content = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                    content.set_valign(gtk::Align::Center);

                    let icon_name = icons
                        .as_mut()
                        .map(|cache| cache.name(&app_id))
                        .unwrap_or_else(|| "application-x-executable-symbolic".into());

                    let image = gtk::Image::from_icon_name(&icon_name);
                    image.set_pixel_size(16);
                    content.append(&image);

                    let label = gtk::Label::new(Some(&display_title));
                    label.add_css_class("task-title");
                    label.set_single_line_mode(true);
                    label.set_ellipsize(pango::EllipsizeMode::None);
                    label.set_attributes(Some(&title_fade_attrs(&display_title)));
                    label.set_xalign(0.0);
                    content.append(&label);

                    focus_btn.set_child(Some(&content));

                    let win_id_focus = id;
                    focus_btn.connect_clicked(move |_| {
                        spawn_detached(
                            "niri",
                            &[
                                "msg",
                                "action",
                                "focus-window",
                                "--id",
                                &win_id_focus.to_string(),
                            ],
                        );
                    });

                    let close_btn = gtk::Button::with_label("\u{f00d}");
                    close_btn.add_css_class("task-close");
                    close_btn.set_valign(gtk::Align::Center);
                    close_btn.set_tooltip_text(Some("Close window"));

                    let win_id_close = id;
                    close_btn.connect_clicked(move |_| {
                        spawn_detached(
                            "niri",
                            &[
                                "msg",
                                "action",
                                "close-window",
                                "--id",
                                &win_id_close.to_string(),
                            ],
                        );
                    });

                    b.append(&focus_btn);
                    b.append(&close_btn);
                    tasks.append(&b);

                    let box_fade = b.clone();
                    glib::idle_add_local_once(move || {
                        box_fade.remove_css_class("fade-in");
                    });

                    b
                };

                items_map.insert(id, item_box);
            }
        };

        refresh(3);

        let mut last_refresh = Instant::now() - Duration::from_secs(1);
        let mut pending_mask = 0u8;

        glib::timeout_add_local(Duration::from_millis(100), move || {
            while let Ok(changed) = updates_rx.try_recv() {
                pending_mask |= changed;
            }

            if pending_mask != 0 && last_refresh.elapsed() >= Duration::from_millis(250) {
                refresh(pending_mask);
                last_refresh = Instant::now();
                pending_mask = 0;
            }

            glib::ControlFlow::Continue
        });
    }

    // Volume polling (750ms, skips updates when unchanged)
    {
        let volume_value = volume_value.clone();
        let volume_icon = volume_icon.clone();
        let mut last_icon_key = String::new();
        let mut last_label = String::new();

        glib::timeout_add_local(Duration::from_millis(750), move || {
            let v = command(&["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"]);

            let (volume_icon_name, volume_label) = if v.contains("MUTED") {
                (None, "0%".to_string())
            } else if let Some(x) = v
                .split_whitespace()
                .nth(1)
                .and_then(|val| val.parse::<f32>().ok())
            {
                let percent = (x * 100.0) as i32;
                let icon = if percent == 0 {
                    None
                } else if percent < 50 {
                    Some("volume_down")
                } else {
                    Some("volume_up")
                };
                (icon, format!("{percent}%"))
            } else {
                (None, "--%".to_string())
            };

            let icon_key = volume_icon_name.unwrap_or("");
            if last_icon_key != icon_key {
                if let Some(name) = volume_icon_name {
                    set_material_icon(&volume_icon, name);
                    volume_icon.set_visible(true);
                } else {
                    volume_icon.set_visible(false);
                }
                last_icon_key = icon_key.to_string();
            }

            if last_label != volume_label {
                volume_value.set_text(&volume_label);
                last_label = volume_label;
            }

            glib::ControlFlow::Continue
        });
    }

    // Clock, CPU, Memory, Battery, and CSS refresh (1000ms)
    {
        let clock_hh = clock_hh.clone();
        let clock_mm = clock_mm.clone();
        let _clock_box = clock_box.clone();
        let cpu = cpu.clone();
        let mem = mem.clone();
        let battery = battery.clone();
        let battery_row = battery_row.clone();
        let battery_icon = battery_icon.clone();
        let css_provider = css_provider.clone();

        let mut last_hh = String::new();
        let mut last_mm = String::new();
        let mut last_cpu_text = String::new();
        let mut last_mem_text = String::new();
        let mut last_battery_text = String::new();
        let mut last_battery_icon = String::new();
        let mut cpu_prev: Option<(u64, u64)> = None;

        glib::timeout_add_local(Duration::from_secs(1), move || {
            if let Ok(now) = glib::DateTime::now_local() {
                let hh = now.format("%H").unwrap_or_default();
                let mm = now.format("%M").unwrap_or_default();
                if hh.as_str() != last_hh {
                    clock_hh.set_text(&hh);
                    last_hh = hh.to_string();
                }
                if mm.as_str() != last_mm {
                    clock_mm.set_text(&mm);
                    last_mm = mm.to_string();
                }
            }

            if let Some(pct) = read_cpu_usage(&mut cpu_prev) {
                let text = format!("{pct}%");
                if text != last_cpu_text {
                    cpu.set_text(&text);
                    last_cpu_text = text;
                }
            }

            if let Some(pct) = read_mem_usage() {
                let text = format!("{pct}%");
                if text != last_mem_text {
                    mem.set_text(&text);
                    last_mem_text = text;
                }
            }

            match read_battery_status() {
                Some((cap, charging)) => {
                    battery_row.set_visible(true);
                    let text = format!("{cap}%");
                    if text != last_battery_text {
                        battery.set_text(&text);
                        last_battery_text = text;
                    }
                    let icon = battery_icon_name(cap, charging);
                    if icon != last_battery_icon {
                        set_material_icon(&battery_icon, icon);
                        last_battery_icon = icon.to_string();
                    }
                }
                None => {
                    battery_row.set_visible(false);
                }
            }

            let current_colors = colors_css();
            if current_colors != loaded_colors {
                loaded_colors = current_colors;
                style(&loaded_colors, &css_provider);
            }

            glib::ControlFlow::Continue
        });
    }

    top.present();
    rail.present();
}
