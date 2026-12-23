
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fs,
    path::PathBuf,
    rc::Rc,
    time::Instant,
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
    name_lower: String,
    desktop: gio_unix::DesktopAppInfo,
}

fn colors_css_path() -> Option<PathBuf> {
    let config_home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".config"))
        })?;

    Some(config_home.join("sol/colors.css"))
}

fn colors_css(path: Option<&PathBuf>) -> String {
    path.and_then(|p| fs::read_to_string(p).ok())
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
    let custom_names: HashSet<&str> = user_colors
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            let rest = trimmed.strip_prefix("@define-color ")?;
            rest.split_whitespace().next()
        })
        .collect();

    let mut css = String::with_capacity(DEFAULT_COLORS.len() + user_colors.len() + 1400);

    for definition in DEFAULT_COLORS.lines() {
        let Some(name) = definition.split_whitespace().nth(1) else {
            continue;
        };

        if !custom_names.contains(name) {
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
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".local/share"))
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

            if !seen_files.insert(path.clone()) {
                continue;
            }

            let Some(desktop) = gio_unix::DesktopAppInfo::from_filename(&path) else {
                continue;
            };

            if !desktop.should_show() {
                continue;
            }

            let name = desktop.name().to_string();
            if name.is_empty() {
                continue;
            }

            let name_lower = name.to_lowercase();
            apps.push(AppEntry {
                name,
                name_lower,
                desktop,
            });
        }
    }

    apps.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    apps
}

fn build_rows(list: &gtk::ListBox, apps: &[AppEntry]) -> Vec<gtk::ListBoxRow> {
    let mut rows = Vec::with_capacity(apps.len());

    for app in apps {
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
        rows.push(row);
    }

    rows
}

fn filter_list(
    list: &gtk::ListBox,
    rows: &[gtk::ListBoxRow],
    apps: &[AppEntry],
    query: &str,
) {
    let trimmed = query.trim();
    let mut first_visible: Option<&gtk::ListBoxRow> = None;

    if trimmed.is_empty() {
        for row in rows {
            row.set_visible(true);
            if first_visible.is_none() {
                first_visible = Some(row);
            }
        }
    } else {
        let needle = trimmed.to_lowercase();
        for (row, app) in rows.iter().zip(apps.iter()) {
            let matched = app.name_lower.contains(&needle);
            row.set_visible(matched);
            if matched && first_visible.is_none() {
                first_visible = Some(row);
            }
        }
    }

    list.select_row(first_visible);
}

fn move_selection(list: &gtk::ListBox, rows: &[gtk::ListBoxRow], step: i32) {
    if rows.is_empty() {
        return;
    }

    let selected_idx = list
        .selected_row()
        .filter(|row| row.is_visible())
        .map(|row| row.index())
        .filter(|&idx| idx >= 0 && (idx as usize) < rows.len());

    match selected_idx {
        Some(start_idx) if step > 0 => {
            for idx in ((start_idx as usize) + 1)..rows.len() {
                if rows[idx].is_visible() {
                    list.select_row(Some(&rows[idx]));
                    return;
                }
            }
        }
        Some(start_idx) if step < 0 => {
            for idx in (0..(start_idx as usize)).rev() {
                if rows[idx].is_visible() {
                    list.select_row(Some(&rows[idx]));
                    return;
                }
            }
        }
        None if step > 0 => {
            for row in rows {
                if row.is_visible() {
                    list.select_row(Some(row));
                    return;
                }
            }
        }
        None if step < 0 => {
            for row in rows.iter().rev() {
                if row.is_visible() {
                    list.select_row(Some(row));
                    return;
                }
            }
        }
        _ => {}
    }
}

fn launch_selected(list: &gtk::ListBox, apps: &[AppEntry]) -> bool {
    let Some(row) = list.selected_row() else {
        return false;
    };

    if !row.is_visible() {
        return false;
    }

    let index = row.index();
    if index < 0 {
        return false;
    }

    let Some(app) = apps.get(index as usize) else {
        return false;
    };

    app.desktop
        .launch(&[], None::<&gio::AppLaunchContext>)
        .is_ok()
}

fn configure_layer(window: &gtk::ApplicationWindow, panel_width: i32) {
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
    let last_x = Cell::new(start);
    let animated_panel = panel.clone();

    panel.add_tick_callback(move |_, _| {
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

        if (x - last_x.get()).abs() >= 0.05 || progress >= 1.0 {
            last_x.set(x);
            position.set(x);
            fixed.move_(&animated_panel, x, 0.0);
        }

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

    let css_path = colors_css_path();
    let css_provider = gtk::CssProvider::new();
    let loaded_colors = Rc::new(RefCell::new(colors_css(css_path.as_ref())));

    style(&loaded_colors.borrow(), &css_provider);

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

    window.set_default_size(panel_width, screen_height - TOP_H);

    let panel = gtk::Box::new(gtk::Orientation::Vertical, 0);
    panel.add_css_class("tau-panel");
    panel.set_size_request(panel_width, screen_height - TOP_H);
    panel.set_vexpand(true);

    let search_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    search_row.add_css_class("tau-search-row");

    let input = gtk::SearchEntry::new();
    input.set_widget_name("input");
    input.set_placeholder_text(Some("Search applications"));
    input.set_hexpand(true);
    search_row.append(&input);

    panel.append(&search_row);

    let scroller = gtk::ScrolledWindow::new();
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroller.set_vexpand(true);

    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.add_css_class("tau-list");

    scroller.set_child(Some(&list));
    panel.append(&scroller);

    let fixed = gtk::Fixed::new();
    fixed.set_size_request(panel_width, screen_height - TOP_H);

    // Start completely outside the left edge.
    fixed.put(&panel, -(panel_width as f64), 0.0);

    window.set_child(Some(&fixed));

    let position = Rc::new(Cell::new(-(panel_width as f64)));
    let generation = Rc::new(Cell::new(0_u64));
    let closing = Rc::new(Cell::new(false));

    let apps = Rc::new(load_apps());
    let rows = Rc::new(build_rows(&list, &apps));

    filter_list(&list, &rows, &apps, "");

    // Live search.
    {
        let apps = apps.clone();
        let rows = rows.clone();
        let list = list.clone();

        input.connect_search_changed(move |entry| {
            filter_list(&list, &rows, &apps, entry.text().as_str());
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
        let apps = apps.clone();

        list.connect_row_activated(move |list, _row| {
            if launch_selected(list, &apps) {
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
        let rows = rows.clone();
        let apps = apps.clone();
        let window = window.clone();
        let fixed = fixed.clone();
        let panel = panel.clone();
        let position = position.clone();
        let generation = generation.clone();
        let closing = closing.clone();

        keys.connect_key_pressed(move |_, key, _, _| match key {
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
                move_selection(&list, &rows, 1);
                glib::Propagation::Stop
            }

            gdk::Key::Up => {
                move_selection(&list, &rows, -1);
                glib::Propagation::Stop
            }

            gdk::Key::Return | gdk::Key::KP_Enter => {
                if launch_selected(&list, &apps) {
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
        });
    }

    window.add_controller(keys);

    // Reload Muon's generated palette when colors.css changes.
    if let Some(path) = css_path.clone() {
        let file = gio::File::for_path(&path);
        if let Ok(monitor) = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
            let monitor = Rc::new(monitor);
            let css_provider = css_provider.clone();
            let loaded_colors = loaded_colors.clone();
            let css_path = css_path.clone();

            monitor.connect_changed(move |_, _, _, event| {
                if matches!(
                    event,
                    gio::FileMonitorEvent::Changed
                        | gio::FileMonitorEvent::Created
                        | gio::FileMonitorEvent::ChangesDoneHint
                        | gio::FileMonitorEvent::Deleted
                ) {
                    let next_colors = colors_css(css_path.as_ref());
                    let mut current = loaded_colors.borrow_mut();
                    if *current != next_colors {
                        *current = next_colors.clone();
                        style(&next_colors, &css_provider);
                    }
                }
            });

            // Keep monitor alive for the lifetime of the window.
            let monitor_holder = Rc::new(RefCell::new(Some(monitor)));
            window.connect_destroy(move |_| {
                monitor_holder.borrow_mut().take();
            });
        }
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
