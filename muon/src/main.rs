use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use serde_json::Value;
mod tray;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TOP_H: i32 = 32;
const RAIL_W: i32 = 42;

const DEFAULT_COLORS: &str = "@define-color window_bg_color #131314;\n@define-color window_fg_color #e4e2e3;\n@define-color accent_color #b9c8db;\n@define-color secondary_color #f9e2af;\n@define-color tertiary_color #bbe8c1;";

fn colors_css() -> String {
    let path = format!(
        "{}/.config/sol/colors.css",
        std::env::var("HOME").unwrap_or_default()
    );
    fs::read_to_string(path).unwrap_or_default()
}

fn command(args: &[&str]) -> String {
    Command::new(args[0])
        .args(&args[1..])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn niri_json(what: &str) -> Value {
    serde_json::from_str(&command(&["niri", "msg", "--json", what])).unwrap_or(Value::Null)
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
        .find(|workspace| workspace.0 == workspace_id)
        .map(|workspace| workspace.3.as_str())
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
            if let Ok(entries) = fs::read_dir(dir) {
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

                    let Ok(contents) = fs::read_to_string(path) else {
                        continue;
                    };

                    let mut in_entry = false;
                    let mut icon = None;

                    for line in contents.lines() {
                        if line.starts_with('[') {
                            in_entry = line.trim() == "[Desktop Entry]";
                            continue;
                        }

                        if in_entry {
                            if let Some(value) = line.strip_prefix("Icon=") {
                                icon = Some(value.trim().to_string());
                                break;
                            }
                        }
                    }

                    if let Some(icon) = icon {
                        desktop.insert(stem, icon);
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

        let name = self
            .desktop
            .get(&app_id.to_ascii_lowercase())
            .filter(|name| self.theme.has_icon(name))
            .cloned()
            .or_else(|| {
                [app_id.to_string(), app_id.to_ascii_lowercase()]
                    .into_iter()
                    .find(|name| self.theme.has_icon(name))
            })
            .unwrap_or_else(|| "application-x-executable-symbolic".into());

        self.cache.insert(app_id.to_string(), name.clone());
        name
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
    let image = gtk::Image::from_icon_name(&format!("{name}-symbolic"));
    image.add_css_class("bar-icon");
    image.set_pixel_size(16);
    image
}

fn set_material_icon(image: &gtk::Image, name: &str) {
    image.set_icon_name(Some(&format!("{name}-symbolic")));
}

fn button(text: &str, css: &str) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    b.add_css_class("module");
    b.add_css_class(css);
    b
}

fn icon_button(name: &str, css: &str) -> gtk::Button {
    let b = button("", css);
    b.set_child(Some(&material_icon(name)));
    b
}

fn style(user_colors: &str, provider: &gtk::CssProvider) {
    let mut css = String::new();

    for definition in DEFAULT_COLORS.lines() {
        let Some(name) = definition.split_whitespace().nth(1) else {
            continue;
        };

        if !user_colors.lines().any(|line| {
            line.trim_start()
                .starts_with(&format!("@define-color {name} "))
        }) {
            css.push_str(definition);
            css.push('\n');
        }
    }

    css.push_str(user_colors);
    css.push_str(
	    "\n* { font-family: 'GoMono Nerd Font Propo', monospace; font-size: 13px; color: @window_fg_color; border-radius: 0; min-height: 0; } .bar-icon { color: @window_fg_color; } window, .bar-root { background: @window_bg_color; } .module { padding: 0 6px; } .top-row .module { transition: all 300ms ease; } button { background: transparent; border: 1px solid transparent; box-shadow: none; padding: 0 6px; transition: all 300ms ease; } .top-row .module:hover, .top-row button.clock:hover { border-top: 1px solid @tertiary_color; box-shadow: inset 2px 14px 13px -20px alpha(@tertiary_color, 0.7); } .top-row button.clock { padding: 0; } .top-row button.search { background: @window_fg_color; } .top-row button.search .bar-icon { color: @window_bg_color; } .active { color: @window_fg_color; } .occupied { opacity: 1; } .empty { opacity: 0.5; } .workspace { min-width: 42px; padding: 0; } .workspace button { padding: 0; } .notifications { padding: 0; margin: 0; } .top-right .module { padding: 0 6px; } .top-right .notifications { padding: 0; } .rail button { min-width: 40px; min-height: 30px; padding: 2px 0; border: 1px solid transparent; transition: all 300ms ease; } .rail button.task.active, .rail button.task:hover { border-left: 1px solid @tertiary_color; box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7); } .rail button.tray-toggle:hover { border-top: 1px solid @tertiary_color; box-shadow: inset 2px 14px 13px -20px alpha(@tertiary_color, 0.7); } .rail button.task.fullscreen { border-left: 1px solid @secondary_color; box-shadow: inset 14px 2px 13px -20px alpha(@secondary_color, 0.7); } .tray-layer-window { background: transparent; border: none; box-shadow: none; } popover { background: @window_bg_color; border: none; box-shadow: none; } .tray-menu { background: alpha(@window_bg_color, 0.94); border: none; box-shadow: none; padding: 0; } .tray-menu-item { min-width: 180px; min-height: 30px; padding: 4px 8px; font-size: 16px; border: none; box-shadow: none; } .tray-menu-item:focus, .tray-menu-close:focus { outline-style: none; border: none; box-shadow: none; } .tray-menu-close { min-width: 28px; min-height: 28px; padding: 0; }"
    );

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

    let overlay = gtk::Overlay::new();
    overlay.add_css_class("bar-root");
    overlay.set_size_request(-1, TOP_H);
    top.set_child(Some(&overlay));

    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.add_css_class("top-row");
    overlay.set_child(Some(&row));

    // Search button now sits before the workspaces.
    let search = icon_button("search", "task");
	search.add_css_class("search");
    search.set_size_request(RAIL_W, TOP_H);
    search.set_tooltip_text(Some("Search"));
    search.connect_clicked(|_| {
        let _ = Command::new("tau").spawn();
    });
    row.append(&search);

    let wsbox = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&wsbox);

    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    row.append(&spacer);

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

    let clock = button("--:--", "clock");
    clock.set_halign(gtk::Align::Center);
    clock.set_valign(gtk::Align::Center);
    overlay.add_overlay(&clock);

    notify.connect_clicked(|_| {
        let _ = Command::new("notify-send")
            .args(["dummy notification test"])
            .spawn();
    });

    let vclick = gtk::GestureClick::new();
    vclick.set_button(3);
    volume.add_controller(vclick.clone());
    vclick.connect_released(|_, _, _, _| {
        let _ = Command::new("wpctl")
            .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
            .spawn();
    });

    let left = gtk::GestureClick::new();
    left.set_button(1);
    volume.add_controller(left.clone());
    left.connect_released(|_, _, _, _| {
        let _ = Command::new("alacritty")
            .args(["--class=Wiremix", "-e", "wiremix"])
            .spawn();
    });

    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
    scroll.connect_scroll(move |_, _, dy| {
        let step = if dy < 0.0 { "5%+" } else { "5%-" };
        let _ = Command::new("wpctl")
            .args(["set-volume", "@DEFAULT_AUDIO_SINK@", step])
            .spawn();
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
    col.add_css_class("rail");
    rail.set_child(Some(&col));

    let tasks = gtk::Box::new(gtk::Orientation::Vertical, 0);
    tasks.set_vexpand(true);
    col.append(&tasks);

    let tray_area = tray::build(app, RAIL_W, screen_height);
    col.append(&tray_area);

    let (updates_tx, updates_rx) = mpsc::channel::<u8>();

    thread::spawn(move || {
        let Ok(mut child) = Command::new("niri")
            .args(["msg", "event-stream"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };

        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let mut mask = 0;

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

                if mask != 0 {
                    if updates_tx.send(mask).is_err() {
                        break;
                    }
                }
            }
        }

        let _ = child.kill();
    });

    {
        let wsbox = wsbox.clone();
        let tasks = tasks.clone();
        let mut icons = AppIcons::new();
        let mut ws: Vec<(i64, i64, bool, String)> = Vec::new();
        let mut win = Vec::new();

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
                let outputs = niri_json("outputs");

                if let Some(a) = wins.as_array() {
                    win.clear();

                    for item in a {
                        if let (Some(id), Some(title)) =
                            (item["id"].as_i64(), item["title"].as_str())
                        {
                            win.push((
                                id,
                                title.to_string(),
                                item["app_id"].as_str().unwrap_or("").to_string(),
                                item["workspace_id"].as_i64(),
                                item["is_focused"].as_bool().unwrap_or(false),
                                false,
                                is_fullscreen_window(item, &ws, &outputs),
                            ));
                        }
                    }
                }
            }

            while let Some(c) = wsbox.first_child() {
                wsbox.remove(&c)
            }

            for i in 1..=5 {
                let current = ws.iter().find(|x| x.1 == i);
                let active = current.is_some_and(|x| x.2);
                let occupied = current.is_some_and(|x| win.iter().any(|w| w.3 == Some(x.0)));
                let icon_name = if active { "favorite_fill1" } else { "favorite" };

                let b = icon_button(
                    icon_name,
                    if active {
                        "active"
                    } else if occupied {
                        "occupied"
                    } else {
                        "empty"
                    },
                );

                b.add_css_class("workspace");
                b.set_size_request(RAIL_W, TOP_H);

                let n = i;
                b.connect_clicked(move |_| {
                    let _ = Command::new("niri")
                        .args(["msg", "action", "focus-workspace", &n.to_string()])
                        .spawn();
                });

                wsbox.append(&b);
            }

            while let Some(c) = tasks.first_child() {
                tasks.remove(&c)
            }

            let shown: Vec<_> = win.iter().take(16).cloned().collect();

            for (id, title, app_id, _workspace_id, focused, maximized, fullscreen) in shown {
                let b = button("", if focused { "active" } else { "task" });

                if maximized {
                    b.add_css_class("maximized");
                }

                if fullscreen {
                    b.add_css_class("fullscreen");
                }

                b.add_css_class("task");
                b.set_size_request(RAIL_W, 30);

                let icon_name = icons
                    .as_mut()
                    .map(|cache| cache.name(&app_id))
                    .unwrap_or_else(|| "application-x-executable-symbolic".into());

                let image = gtk::Image::from_icon_name(&icon_name);
                image.set_pixel_size(20);
                b.set_child(Some(&image));
                b.set_tooltip_text(Some(&title));

                let n = id;
                b.connect_clicked(move |_| {
                    let _ = Command::new("niri")
                        .args(["msg", "action", "focus-window", "--id", &n.to_string()])
                        .spawn();
                });

                tasks.append(&b);
            }
        };

        refresh(3);

        let mut last_refresh = Instant::now() - Duration::from_secs(1);
        let mut pending_mask = 0;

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

    {
        let clock = clock.clone();
        let cpu = cpu.clone();
        let mem = mem.clone();
        let battery = battery.clone();
        let battery_row = battery_row.clone();
        let battery_icon = battery_icon.clone();
        let volume_value = volume_value.clone();
        let volume_icon = volume_icon.clone();

        let last_volume_icon = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let volume_icon_state = last_volume_icon.clone();

        glib::timeout_add_local(Duration::from_millis(200), move || {
            let v = command(&["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"]);

            let (volume_icon_name, volume_label) = if v.contains("MUTED") {
                (None, "0%".to_string())
            } else if let Some(x) = v
                .split_whitespace()
                .nth(1)
                .and_then(|v| v.parse::<f32>().ok())
            {
                let percent = (x * 100.0) as i32;

                (
                    if percent == 0 {
                        None
                    } else if percent < 50 {
                        Some("volume_down")
                    } else {
                        Some("volume_up")
                    },
                    format!("{percent}%"),
                )
            } else {
                (None, "--%".to_string())
            };

            let icon_key = volume_icon_name.unwrap_or("");
            let mut last_icon = volume_icon_state.borrow_mut();

            if *last_icon != icon_key {
                if let Some(name) = volume_icon_name {
                    set_material_icon(&volume_icon, name);
                    volume_icon.set_visible(true);
                } else {
                    volume_icon.set_visible(false);
                }

                *last_icon = icon_key.into();
            }

            volume_value.set_text(&volume_label);
            glib::ControlFlow::Continue
        });

        let css_provider = css_provider.clone();
        let mut last_battery_icon = String::new();
        let mut cpu_sampled = false;

        let mut refresh_status = move || {
            if let Ok(now) = glib::DateTime::now_local() {
                clock.set_label(&now.format("%H:%M").unwrap_or_default());
                clock.set_tooltip_text(Some(&now.format("%A, %B %Y").unwrap_or_default()));
            }

            if let Ok(s) = fs::read_to_string("/proc/stat") {
                if let Some(line) = s.lines().next() {
                    let v: Vec<u64> = line
                        .split_whitespace()
                        .skip(1)
                        .filter_map(|x| x.parse().ok())
                        .collect();

                    if v.len() > 4 {
                        let total = v.iter().take(8).copied().fold(0, u64::saturating_add);
                        let idle = v[3].saturating_add(v[4]);
                        let old = CPU.with(|x| x.replace((total, idle)));
                        let dt = total.saturating_sub(old.0);
                        let di = idle.saturating_sub(old.1).min(dt);

                        if cpu_sampled && dt > 0 {
                            cpu.set_text(&format!(
                                "{}%",
                                100u64.saturating_mul(dt - di) / dt
                            ));
                        }

                        cpu_sampled = true;
                    }
                }
            }

            if let Ok(s) = fs::read_to_string("/proc/meminfo") {
                let n: Vec<u64> = s
                    .lines()
                    .filter_map(|l| l.split_whitespace().nth(1)?.parse().ok())
                    .take(3)
                    .collect();

                if n.len() == 3 && n[0] > 0 {
                    mem.set_text(&format!(
                        "{}%",
                        100u64.saturating_mul(n[0].saturating_sub(n[2])) / n[0]
                    ));
                }
            }

            let mut found_battery = false;

            if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
                for ent in entries.flatten() {
                    let path = ent.path();

                    if path.join("capacity").exists() {
                        found_battery = true;

                        let pct = fs::read_to_string(path.join("capacity"))
                            .unwrap_or_default();
                        let status = fs::read_to_string(path.join("status"))
                            .unwrap_or_default();

                        battery.set_text(&format!("{}%", pct.trim()));

                        let icon_name = if status.trim() == "Charging" {
                            "battery_charging_full"
                        } else {
                            "battery_full"
                        };

                        if last_battery_icon != icon_name {
                            set_material_icon(&battery_icon, icon_name);
                            last_battery_icon = icon_name.into();
                        }

                        battery_row.set_visible(true);
                        break;
                    }
                }
            }

            if !found_battery {
                battery_row.set_visible(false);
            }

            let css = colors_css();

            if loaded_colors != css {
                loaded_colors = css.clone();
                style(&css, &css_provider);
            }

            glib::ControlFlow::Continue
        };

        refresh_status();
        glib::timeout_add_seconds_local(1, refresh_status);
    }

    top.present();
    rail.present();
}

thread_local! {
    static CPU: RefCell<(u64, u64)> = const { RefCell::new((0, 0)) };
}
