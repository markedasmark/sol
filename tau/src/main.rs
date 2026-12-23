use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs,
    rc::Rc,
    time::{Duration, Instant},
};

const TOP_H: i32 = 32;
const LEFT_RAIL_WIDTH: i32 = 42;
const PANEL_WIDTH_PERCENT: f64 = 0.20;

const DEFAULT_COLORS: &str = "@define-color window_bg_color #131314;\n
@define-color window_fg_color #e4e2e3;\n
@define-color accent_color #b9c8db;\n
@define-color secondary_color #f9e2af;\n
@define-color tertiary_color #bbe8c1;";

#[derive(Clone)]
struct AppEntry {
    name: String,
    desktop: gio_unix::DesktopAppInfo,
}

fn colors_css() -> String {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        });

    config_home
        .map(|path| fs::read_to_string(path.join("sol/colors.css")).unwrap_or_default())
        .unwrap_or_default()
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
        r#"
* {
    transition: all 0.3s cubic-bezier(0.43, -0.03, 0, 1.2);
    border-radius: 0;
    font-family: 'GoMono Nerd Font Propo', monospace;
    color: @window_fg_color;
    min-height: 0;
}

window,
.tau-overlay {
    background: transparent;
}

.tau-panel {
    background-color: @window_bg_color;
    border: none;
    box-shadow: none;
}

.tau-search-row {
    margin: 5px;
    padding: 5px 8px;
    background-color: @window_bg_color;
    border: 1px solid transparent;
}

.tau-search-row:focus-within {
    margin-left: 8px;
    border-left: 1px solid @tertiary_color;
    box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7);
}

.tau-search-icon {
    color: @window_fg_color;
    margin-right: 2px;
}

#input {
    margin: 0;
    padding: 5px 4px;
    color: @window_fg_color;
    background-color: transparent;
    border: none;
    box-shadow: none;
    font-size: 17px;
    outline: none;
}

#input:focus {
    outline: none;
    box-shadow: none;
}

.tau-list {
    background: transparent;
    padding: 0 5px 5px 5px;
}

#entry {
    margin-left: 0;
    padding: 5px 8px 5px 12px;
    background: transparent;
    border: none;
    outline: none;
}

#entry:selected {
    margin-left: 8px;
    background-color: transparent;
    box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7);
    border-left: 1px solid @tertiary_color;
    outline: none;
}

#entry:hover {
    background-color: alpha(@tertiary_color, 0.08);
    box-shadow: inset 14px 2px 13px -20px alpha(@tertiary_color, 0.7);
}

.tau-app-icon {
    margin-right: 8px;
}

.tau-app-name {
    font-size: 15px;
}

scrolledwindow,
viewport {
    background: transparent;
    border: none;
}
"#,
    );

    provider.load_from_data(&css);
}

fn load_apps() -> Vec<AppEntry> {
    let mut apps = Vec::new();
    let mut seen_files = HashSet::new();

    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".local/share"))
        });

    let data_dirs = std::env::var_os("XDG_DATA_DIRS")
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());

    let mut directories = Vec::new();

    if let Some(path) = data_home {
        directories.push(path.join("applications"));
    }

    directories.extend(
        std::env::split_paths(&data_dirs)
            .map(|path| path.join("applications")),
    );

    for directory in directories {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();

            if path.extension().and_then(|ext| ext.to_str()) != Some("desktop") {
                continue;
            }

            let Some(path_string) = path.to_str() else {
                continue;
            };

            if !seen_files.insert(path_string.to_string()) {
                continue;
            }

            let Ok(contents) = fs::read_to_string(&path) else {
                continue;
            };

            let mut in_desktop_entry = false;
            let mut hidden = false;

            for line in contents.lines() {
                if line.starts_with('[') {
                    in_desktop_entry = line.trim() == "[Desktop Entry]";
                    continue;
                }

                if in_desktop_entry
                    && (line.trim() == "Hidden=true"
                        || line.trim() == "NoDisplay=true")
                {
                    hidden = true;
                    break;
                }
            }

            if hidden {
                continue;
            }

            let Some(desktop) =
                gio_unix::DesktopAppInfo::from_filename(&path)
            else {
                continue;
            };

            if !desktop.should_show() {
                continue;
            }

            let name = desktop.name().to_string();

            if !name.is_empty() {
                apps.push(AppEntry { name, desktop });
            }
        }
    }

    apps.sort_by(|a, b| {
        a.name.to_lowercase().cmp(&b.name.to_lowercase())
    });

    apps
}

fn clear_list(list: &gtk::ListBox) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

fn populate_list(
    list: &gtk::ListBox,
    apps: &[AppEntry],
    filtered_apps: &RefCell<Vec<gio_unix::DesktopAppInfo>>,
    query: &str,
) {
    clear_list(list);

    let query = query.trim().to_lowercase();

    let matches: Vec<&AppEntry> = apps
        .iter()
        .filter(|app| app.name.to_lowercase().contains(&query))
        .collect();

    *filtered_apps.borrow_mut() = matches
        .iter()
        .map(|app| app.desktop.clone())
        .collect();

    for app in matches {
        let row = gtk::ListBoxRow::new();
        row.set_widget_name("entry");

        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.set_valign(gtk::Align::Center);

        let image = if let Some(icon) = app.desktop.icon() {
            gtk::Image::from_gicon(&icon)
        } else {
            gtk::Image::from_icon_name("application-x-executable-symbolic")
        };

        image.set_pixel_size(16);
        image.add_css_class("tau-app-icon");
        content.append(&image);

        let label = gtk::Label::new(Some(&app.name));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.add_css_class("tau-app-name");
        content.append(&label);

        row.set_child(Some(&content));
        list.append(&row);
    }

    if let Some(first) = list.row_at_index(0) {
        list.select_row(Some(&first));
    }
}

fn launch_selected(
    list: &gtk::ListBox,
    filtered_apps: &RefCell<Vec<gio_unix::DesktopAppInfo>>,
) -> bool {
    let Some(row) = list.selected_row() else {
        return false;
    };

    let index = row.index() as usize;
    let apps = filtered_apps.borrow();

    let Some(desktop) = apps.get(index) else {
        return false;
    };

    desktop
        .launch(&[], None::<&gio::AppLaunchContext>)
        .is_ok()
}

fn configure_layer(
    window: &gtk::ApplicationWindow,
    panel_width: i32,
) {
    window.set_title(Some("tau"));
    window.set_decorated(false);
    window.set_resizable(false);

    window.init_layer_shell();
    window.set_layer(Layer::Top);
    window.set_keyboard_mode(KeyboardMode::Exclusive);

    window.set_anchor(Edge::Top, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Right, false);

    window.set_margin(Edge::Top, TOP_H);
    window.set_margin(Edge::Left, LEFT_RAIL_WIDTH);

    window.set_size_request(panel_width, -1);
    window.set_exclusive_zone(-1);
}

fn animate_to(
    fixed: gtk::Fixed,
    panel: gtk::Box,
    window: Option<gtk::ApplicationWindow>,
    position: Rc<Cell<f64>>,
    generation: Rc<Cell<u64>>,
    target: f64,
) {
    let animation_id = generation.get() + 1;
    generation.set(animation_id);

    let start = position.get();
    let distance = target - start;
    let began = Instant::now();

    glib::timeout_add_local(Duration::from_millis(8), move || {
        if generation.get() != animation_id {
            return glib::ControlFlow::Break;
        }

        let progress = (began.elapsed().as_secs_f64() / 0.3).min(1.0);

        // Exponential ease-out.
        let eased = if progress >= 1.0 {
            1.0
        } else {
            1.0 - 2.0_f64.powf(-10.0 * progress)
        };

        let x = if progress >= 1.0 {
            target
        } else {
            start + distance * eased
        };

        position.set(x);
        fixed.move_(&panel, x, 0.0);

        if progress >= 1.0 {
            if let Some(window) = &window {
                window.close();
            }

            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn close_animated(
    fixed: &gtk::Fixed,
    panel: &gtk::Box,
    window: &gtk::ApplicationWindow,
    position: &Rc<Cell<f64>>,
    generation: &Rc<Cell<u64>>,
    closing: &Rc<Cell<bool>>,
    panel_width: i32,
) {
    if closing.replace(true) {
        return;
    }

    animate_to(
        fixed.clone(),
        panel.clone(),
        Some(window.clone()),
        position.clone(),
        generation.clone(),
        -(panel_width as f64),
    );
}

fn main() {
    let application = gtk::Application::new(
        Some("org.sol.tau"),
        gio::ApplicationFlags::empty(), 
    );

    application.connect_activate(build);
    application.run();
}

fn build(application: &gtk::Application) {
    if !application.windows().is_empty() {
        return;
    }
    let css_provider = gtk::CssProvider::new();
    let mut loaded_colors = colors_css();

    style(&loaded_colors, &css_provider);

    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }

    let (screen_width, screen_height) =
        screen_geometry().unwrap_or((1280, 720));

    let panel_width =
        ((screen_width as f64) * PANEL_WIDTH_PERCENT).round() as i32;

    let window = gtk::ApplicationWindow::new(application);
    configure_layer(&window, panel_width);

    window.set_default_size(
        panel_width,
        screen_height - TOP_H,
    );

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("tau-panel");
    panel.set_size_request(panel_width, -1);
    panel.set_vexpand(true);

    let search_row = gtk::Box::new(
        gtk::Orientation::Horizontal,
        6,
    );

    search_row.add_css_class("tau-search-row");

    let input = gtk::SearchEntry::new();
    input.set_widget_name("input");
    input.set_placeholder_text(Some("Search applications"));
    input.set_hexpand(true);
    search_row.append(&input);

    panel.append(&search_row);

    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(
        gtk::PolicyType::Never,
        gtk::PolicyType::Automatic,
    );
    scroller.set_vexpand(true);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.add_css_class("tau-list");

    scroller.set_child(Some(&list));
    panel.append(&scroller);

    let fixed = gtk::Fixed::new();
    fixed.set_size_request(panel_width, screen_height - TOP_H);

    panel.set_size_request(panel_width, screen_height - TOP_H);

    // Start completely outside the left edge.
    fixed.put(&panel, -(panel_width as f64), 0.0);

    window.set_child(Some(&fixed));

    let position = Rc::new(Cell::new(-(panel_width as f64)));
    let generation = Rc::new(Cell::new(0_u64));
    let closing = Rc::new(Cell::new(false));

    let apps = Rc::new(load_apps());

    let filtered_apps = Rc::new(
        RefCell::new(Vec::<gio_unix::DesktopAppInfo>::new()),
    );

    populate_list(
        &list,
        &apps,
        &filtered_apps,
        "",
    );

    // Live search.
    {
        let apps = apps.clone();
        let list = list.clone();
        let filtered_apps = filtered_apps.clone();

        input.connect_search_changed(move |entry| {
            populate_list(
                &list,
                &apps,
                &filtered_apps,
                entry.text().as_str(),
            );
        });
    }

    // Launch on row activation.
    {
        let window = window.clone();
        let fixed = fixed.clone();
        let panel = panel.clone();
        let position = position.clone();
        let generation = generation.clone();
        let closing = closing.clone();
        let filtered_apps = filtered_apps.clone();

        list.connect_row_activated(move |list, _row| {
            if launch_selected(list, &filtered_apps) {
                close_animated(
                    &fixed,
                    &panel,
                    &window,
                    &position,
                    &generation,
                    &closing,
                    panel_width,
                );
            }
        });
    }

    // Keyboard navigation and shortcuts.
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);

    {
        let list = list.clone();
        let window = window.clone();
        let fixed = fixed.clone();
        let panel = panel.clone();
        let position = position.clone();
        let generation = generation.clone();
        let closing = closing.clone();
        let filtered_apps = filtered_apps.clone();

        keys.connect_key_pressed(move |_, key, _, _| {
            match key {
                gdk::Key::Escape => {
                    close_animated(
                        &fixed,
                        &panel,
                        &window,
                        &position,
                        &generation,
                        &closing,
                        panel_width,
                    );

                    glib::Propagation::Stop
                }

                gdk::Key::Down => {
                    let count = filtered_apps.borrow().len() as i32;

                    if count > 0 {
                        let current = list
                            .selected_row()
                            .map(|row| row.index())
                            .unwrap_or(-1);

                        let next = (current + 1).min(count - 1);

                        if let Some(row) = list.row_at_index(next) {
                            list.select_row(Some(&row));
                        }
                    }

                    glib::Propagation::Stop
                }

                gdk::Key::Up => {
                    let count = filtered_apps.borrow().len() as i32;

                    if count > 0 {
                        let current = list
                            .selected_row()
                            .map(|row| row.index())
                            .unwrap_or(0);

                        let previous = (current - 1).max(0);

                        if let Some(row) = list.row_at_index(previous) {
                            list.select_row(Some(&row));
                        }
                    }

                    glib::Propagation::Stop
                }

                gdk::Key::Return | gdk::Key::KP_Enter => {
                    if launch_selected(&list, &filtered_apps) {
                        close_animated(
                            &fixed,
                            &panel,
                            &window,
                            &position,
                            &generation,
                            &closing,
                            panel_width,
                        );
                    }

                    glib::Propagation::Stop
                }

                _ => glib::Propagation::Proceed,
            }
        });
    }

    window.add_controller(keys);

    // Reload Muon's generated palette while Tau is open.
    {
        let css_provider = css_provider.clone();

        glib::timeout_add_seconds_local(1, move || {
            let colors = colors_css();

            if colors != loaded_colors {
                loaded_colors = colors.clone();
                style(&colors, &css_provider);
            }

            glib::ControlFlow::Continue
        });
    }

    window.present();

    // Slide in from the left.
    animate_to(
        fixed.clone(),
        panel.clone(),
        None,
        position.clone(),
        generation.clone(),
        0.0,
    );

    input.grab_focus();
}
