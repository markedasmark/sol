use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};

use gtk::{gdk, glib, prelude::*, subclass::prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use status_notifier::{Host, Item, MenuNode, ScrollOrientation, ToggleState, ToggleType};

type SharedHost = Rc<RefCell<Host>>;
const ANIMATION_DURATION: std::time::Duration = std::time::Duration::from_millis(600);
const MENU_WIDTH: i32 = 180;
const MENU_GAP: i32 = 8;
const MENU_BOTTOM_MARGIN: i32 = 8;

#[derive(Clone, Copy)]
struct Animation {
    from: f64,
    to: f64,
    started: Instant,
}

mod drawer_imp {
    use super::*;

    #[derive(Default)]
    pub struct Drawer {
        pub child: RefCell<Option<gtk::Widget>>,
        pub progress: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Drawer {
        const NAME: &'static str = "MuonTrayDrawer";
        type Type = super::Drawer;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("muontraydrawer");
            klass.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for Drawer {
        fn dispose(&self) {
            if let Some(child) = self.child.borrow_mut().take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Drawer {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().as_ref().cloned() else {
                return (0, 0, -1, -1);
            };
            let (minimum, natural, min_baseline, nat_baseline) =
                child.measure(orientation, for_size);
            if orientation == gtk::Orientation::Vertical {
                let progress = self.progress.get();
                (
                    (minimum as f64 * progress).round() as i32,
                    (natural as f64 * progress).round() as i32,
                    min_baseline,
                    nat_baseline,
                )
            } else {
                (minimum, natural, min_baseline, nat_baseline)
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            if let Some(child) = self.child.borrow().as_ref() {
                let (_, natural_height, _, _) = child.measure(gtk::Orientation::Vertical, width);
                child.allocate(width, natural_height, -1, None);
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(child) = self.child.borrow().as_ref() {
                self.obj().snapshot_child(child, snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct Drawer(ObjectSubclass<drawer_imp::Drawer>)
        @extends gtk::Widget,
        @implements gtk::Buildable, gtk::ConstraintTarget;
}

impl Drawer {
    fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let drawer: Self = glib::Object::new();
        drawer.set_overflow(gtk::Overflow::Hidden);
        drawer.set_child(child);
        drawer
    }

    fn set_child(&self, child: &impl IsA<gtk::Widget>) {
        let imp = self.imp();
        if let Some(old_child) = imp.child.borrow_mut().take() {
            old_child.unparent();
        }
        child.set_parent(self);
        *imp.child.borrow_mut() = Some(child.clone().upcast());
    }

    fn set_progress(&self, progress: f64) {
        self.imp().progress.set(progress.clamp(0.0, 1.0));
        self.queue_resize();
        self.queue_draw();
    }
}

pub fn build(app: &gtk::Application, width: i32, screen_height: i32) -> gtk::Box {
    let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    area.set_size_request(width, -1);
    area.add_css_class("tray-area");

    let toggle = gtk::Button::new();
    toggle.add_css_class("tray");
    toggle.add_css_class("tray-toggle");
    toggle.set_size_request(width, 30);
    toggle.set_visible(false);

    let angle = Rc::new(Cell::new(0.0_f64));
    let arrow = gtk::DrawingArea::new();
    arrow.set_content_width(20);
    arrow.set_content_height(20);
    arrow.set_size_request(20, 20);
    {
        let angle = angle.clone();
        arrow.set_draw_func(move |widget, context, draw_width, draw_height| {
            let color = widget.style_context().color();
            context.set_source_rgba(
                color.red() as f64,
                color.green() as f64,
                color.blue() as f64,
                color.alpha() as f64,
            );
            context.set_line_width(2.0);
            context.set_line_cap(gtk::cairo::LineCap::Round);
            context.set_line_join(gtk::cairo::LineJoin::Round);
            context.translate(draw_width as f64 / 2.0, draw_height as f64 / 2.0);
            context.rotate(angle.get());
            context.move_to(-5.0, 2.5);
            context.line_to(0.0, -2.5);
            context.line_to(5.0, 2.5);
            let _ = context.stroke();
        });
    }
    toggle.set_child(Some(&arrow));

    let items = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let drawer = Drawer::new(&items);
    area.append(&toggle);
    area.append(&drawer);

    let progress = Rc::new(Cell::new(0.0_f64));
    let animation = Rc::new(RefCell::new(Animation {
        from: 0.0,
        to: 0.0,
        started: Instant::now(),
    }));
    let animating = Rc::new(Cell::new(false));
    let set_expanded: Rc<dyn Fn(bool)> = {
        let area = area.clone();
        let drawer = drawer.clone();
        let arrow = arrow.clone();
        let progress = progress.clone();
        let animation = animation.clone();
        let animating = animating.clone();
        let angle = angle.clone();
        Rc::new(move |expanded| {
            let from = progress.get();
            let to = if expanded { 1.0 } else { 0.0 };
            if (from - to).abs() < f64::EPSILON && !animating.get() {
                return;
            }
            *animation.borrow_mut() = Animation {
                from,
                to,
                started: Instant::now(),
            };
            let animations_enabled =
                gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations());
            if !animations_enabled {
                progress.set(to);
                drawer.set_progress(to);
                angle.set(std::f64::consts::PI * to);
                arrow.queue_draw();
                if animating.get() {
                    animation.borrow_mut().started = Instant::now() - ANIMATION_DURATION;
                }
                return;
            }
            if animating.replace(true) {
                return;
            }

            let progress = progress.clone();
            let animation = animation.clone();
            let animating = animating.clone();
            let drawer = drawer.clone();
            let arrow = arrow.clone();
            let angle = angle.clone();
            let settings = gtk::Settings::default();
            area.add_tick_callback(move |_, _| {
                let animation = *animation.borrow();
                if settings
                    .as_ref()
                    .is_some_and(|settings| !settings.is_gtk_enable_animations())
                {
                    progress.set(animation.to);
                    drawer.set_progress(animation.to);
                    angle.set(std::f64::consts::PI * animation.to);
                    arrow.queue_draw();
                    animating.set(false);
                    return glib::ControlFlow::Break;
                }
                let t = (animation.started.elapsed().as_secs_f64()
                    / ANIMATION_DURATION.as_secs_f64())
                .clamp(0.0, 1.0);
                let eased = t * t * (3.0 - 2.0 * t);
                let value = animation.from + (animation.to - animation.from) * eased;
                progress.set(value);
                drawer.set_progress(value);
                angle.set(std::f64::consts::PI * value);
                arrow.queue_draw();
                if t >= 1.0 {
                    animating.set(false);
                    glib::ControlFlow::Break
                } else {
                    glib::ControlFlow::Continue
                }
            });
        })
    };

    let pointer_inside = Rc::new(Cell::new(false));
    let menu_open = Rc::new(Cell::new(false));
    let hover = gtk::EventControllerMotion::new();
    {
        let pointer_inside = pointer_inside.clone();
        let toggle = toggle.clone();
        let set_expanded = set_expanded.clone();
        hover.connect_enter(move |_, _, _| {
            pointer_inside.set(true);
            if toggle.is_visible() {
                set_expanded(true);
            }
        });
    }
    {
        let pointer_inside = pointer_inside.clone();
        let menu_open = menu_open.clone();
        let set_expanded = set_expanded.clone();
        hover.connect_leave(move |_| {
            pointer_inside.set(false);
            if !menu_open.get() {
                set_expanded(false);
            }
        });
    }
    area.add_controller(hover);

    let icon_theme = gtk::IconTheme::for_display(&gdk::Display::default().expect("GTK display"));
    let mut registered_icon_paths: HashSet<PathBuf> =
        icon_theme.search_path().into_iter().collect();
    let host = match Host::new() {
        Ok(host) => Some(Rc::new(RefCell::new(host))),
        Err(error) => {
            eprintln!("Muon could not start its StatusNotifier host: {error}");
            None
        }
    };

    if let Some(host) = host {
        render_items(
            app,
            &host,
            &items,
            &toggle,
            &icon_theme,
            &mut registered_icon_paths,
            width,
            screen_height,
            &menu_open,
            &pointer_inside,
            &set_expanded,
        );

        let app = app.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(50), move || {
            let mut changed = false;
            let result = host.borrow_mut().process_events(
                |_, _, _| changed = true,
                |error| eprintln!("Muon tray item error: {error}"),
                Some(std::time::Duration::ZERO),
            );
            if let Err(error) = result {
                eprintln!("Muon StatusNotifier connection ended: {error}");
                return glib::ControlFlow::Break;
            }
            if changed {
                render_items(
                    &app,
                    &host,
                    &items,
                    &toggle,
                    &icon_theme,
                    &mut registered_icon_paths,
                    width,
                    screen_height,
                    &menu_open,
                    &pointer_inside,
                    &set_expanded,
                );
            }
            glib::ControlFlow::Continue
        });
    }

    area
}

fn render_items(
    app: &gtk::Application,
    host: &SharedHost,
    items_box: &gtk::Box,
    toggle: &gtk::Button,
    icon_theme: &gtk::IconTheme,
    registered_icon_paths: &mut HashSet<PathBuf>,
    width: i32,
    screen_height: i32,
    menu_open: &Rc<Cell<bool>>,
    pointer_inside: &Rc<Cell<bool>>,
    set_expanded: &Rc<dyn Fn(bool)>,
) {
    while let Some(child) = items_box.first_child() {
        items_box.remove(&child);
    }

    let mut items: Vec<_> = host
        .borrow()
        .get_all_items()
        .map(|(name, item)| (name.clone(), item.clone()))
        .filter(|(_, item)| item.status != "Passive")
        .collect();
    items.sort_by_key(|(_, item)| item.title.to_lowercase());

    for (_, item) in &items {
        if item.icon_theme_path.len() <= 4096 {
            let path = Path::new(&item.icon_theme_path);
            if path.is_absolute()
                && path.is_dir()
                && registered_icon_paths.insert(path.to_path_buf())
            {
                icon_theme.add_search_path(path);
            }
        }
    }

    for (name, item) in &items {
        let Some(image) = item_image(item, icon_theme) else {
            continue;
        };
        let button = gtk::Button::new();
        button.add_css_class("tray-item");
        button.set_size_request(width, 30);
        let tooltip = if item.tool_tip.title.is_empty() {
            item.title.clone()
        } else if item.tool_tip.description.is_empty() {
            item.tool_tip.title.clone()
        } else {
            format!("{}\n{}", item.tool_tip.title, item.tool_tip.description)
        };
        if !tooltip.is_empty() {
            button.set_tooltip_text(Some(&tooltip));
        }
        button.set_child(Some(&image));

        if item.item_is_menu {
            let app = app.clone();
            let host = host.clone();
            let name = name.clone();
            let item = item.clone();
            let icon_theme = icon_theme.clone();
            let menu_open = menu_open.clone();
            let pointer_inside = pointer_inside.clone();
            let set_expanded = set_expanded.clone();
            button.connect_clicked(move |_| {
                show_item_menu(
                    &app,
                    width,
                    screen_height,
                    &name,
                    &item,
                    &host,
                    &icon_theme,
                    &menu_open,
                    &pointer_inside,
                    &set_expanded,
                );
            });
        } else {
            let host = host.clone();
            let name = name.clone();
            button.connect_clicked(move |_| {
                if let Err(error) = host.borrow_mut().item_activate(&name, 0, 0) {
                    eprintln!("Muon could not activate tray item {name}: {error}");
                }
            });
        }

        let right_click = gtk::GestureClick::new();
        right_click.set_button(3);
        {
            let app = app.clone();
            let host = host.clone();
            let name = name.clone();
            let item = item.clone();
            let icon_theme = icon_theme.clone();
            let menu_open = menu_open.clone();
            let pointer_inside = pointer_inside.clone();
            let set_expanded = set_expanded.clone();
            right_click.connect_pressed(move |_, _, _, _| {
                show_item_menu(
                    &app,
                    width,
                    screen_height,
                    &name,
                    &item,
                    &host,
                    &icon_theme,
                    &menu_open,
                    &pointer_inside,
                    &set_expanded,
                );
            });
        }
        button.add_controller(right_click);

        let middle_click = gtk::GestureClick::new();
        middle_click.set_button(2);
        {
            let host = host.clone();
            let name = name.clone();
            middle_click.connect_pressed(move |_, _, _, _| {
                if let Err(error) = host.borrow_mut().item_secondary_activate(&name, 0, 0) {
                    eprintln!("Muon could not secondary-activate tray item {name}: {error}");
                }
            });
        }
        button.add_controller(middle_click);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        {
            let host = host.clone();
            let name = name.clone();
            scroll.connect_scroll(move |_, dx, dy| {
                let (delta, orientation) = if dx.abs() > dy.abs() {
                    ((dx * 120.0).round() as i32, ScrollOrientation::Horizontal)
                } else {
                    ((dy * 120.0).round() as i32, ScrollOrientation::Vertical)
                };
                if delta != 0 {
                    if let Err(error) = host.borrow_mut().item_scroll(&name, delta, orientation) {
                        eprintln!("Muon could not scroll tray item {name}: {error}");
                    }
                }
                glib::Propagation::Stop
            });
        }
        button.add_controller(scroll);

        items_box.append(&button);
    }

    let has_items = items_box.first_child().is_some();
    toggle.set_visible(has_items);
    if !has_items {
        menu_open.set(false);
        set_expanded(false);
    }
}

fn item_image(item: &Item, icon_theme: &gtk::IconTheme) -> Option<gtk::Image> {
    let is_attention = item.status == "NeedsAttention";
    let (preferred_name, preferred_pixmaps, fallback_name, fallback_pixmaps) = if is_attention {
        (
            &item.attention_icon_name,
            &item.attention_icon_pixmap,
            &item.icon_name,
            &item.icon_pixmap,
        )
    } else {
        (
            &item.icon_name,
            &item.icon_pixmap,
            &item.attention_icon_name,
            &item.attention_icon_pixmap,
        )
    };

    for (name, pixmaps) in [
        (preferred_name, preferred_pixmaps),
        (fallback_name, fallback_pixmaps),
    ] {
        if !name.is_empty() && icon_theme.has_icon(name) {
            let image = gtk::Image::from_icon_name(name);
            image.set_pixel_size(20);
            return Some(image);
        }
        let pixmap = pixmaps
            .iter()
            .filter(|pixmap| {
                let [width, height] = pixmap.dimensions;
                width > 0
                    && height > 0
                    && width <= 512
                    && height <= 512
                    && (width as usize)
                        .checked_mul(height as usize)
                        .and_then(|pixels| pixels.checked_mul(4))
                        == Some(pixmap.image_data.len())
            })
            .min_by_key(|pixmap| {
                let [width, height] = pixmap.dimensions;
                ((width - 20).abs() + (height - 20).abs(), width * height)
            });
        if let Some(pixmap) = pixmap
            && let Some(texture) = pixmap_texture(pixmap)
        {
            let image = gtk::Image::new();
            image.set_paintable(Some(&texture));
            image.set_pixel_size(20);
            return Some(image);
        }
    }
    None
}

fn pixmap_texture(pixmap: &status_notifier::Pixmap) -> Option<gdk::MemoryTexture> {
    let [width, height] = pixmap.dimensions;
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let byte_count = pixel_count.checked_mul(4)?;
    if width <= 0
        || height <= 0
        || width > 512
        || height > 512
        || pixmap.image_data.len() != byte_count
    {
        return None;
    }

    let mut rgba = Vec::with_capacity(byte_count);
    for argb in pixmap.image_data.chunks_exact(4) {
        rgba.extend_from_slice(&[argb[1], argb[2], argb[3], argb[0]]);
    }
    let bytes = glib::Bytes::from_owned(rgba);
    Some(gdk::MemoryTexture::new(
        width,
        height,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        width as usize * 4,
    ))
}

#[allow(clippy::too_many_arguments)]
fn show_item_menu(
    app: &gtk::Application,
    width: i32,
    screen_height: i32,
    name: &str,
    item: &Item,
    host: &SharedHost,
    icon_theme: &gtk::IconTheme,
    menu_open: &Rc<Cell<bool>>,
    pointer_inside: &Rc<Cell<bool>>,
    set_expanded: &Rc<dyn Fn(bool)>,
) {
    if matches!(&item.menu, MenuNode::Empty) {
        if let Err(error) = host.borrow_mut().item_context_menu(name, 0, 0) {
            eprintln!("Muon could not open tray item menu {name}: {error}");
        }
        return;
    }

    let window = gtk::ApplicationWindow::new(app);
    window.set_title(Some("Muon tray menu"));
    window.set_decorated(false);
    window.set_resizable(false);
    window.add_css_class("tray-layer-window");
    window.init_layer_shell();
    window.set_namespace(Some("muon-tray-menu"));
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::OnDemand);
    window.set_anchor(Edge::Left, true);
    window.set_anchor(Edge::Bottom, true);
    window.set_anchor(Edge::Right, false);
    window.set_anchor(Edge::Top, false);
    window.set_margin(Edge::Left, width + MENU_GAP);
    window.set_margin(Edge::Bottom, MENU_BOTTOM_MARGIN);
    window.set_exclusive_zone(0);
    window.set_default_size(MENU_WIDTH, -1);

    let weak_window = window.downgrade();
    let menu = menu_contents(&item.menu, name, host, &weak_window, icon_theme);
    menu.set_size_request(MENU_WIDTH, -1);
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_propagate_natural_height(true);
    let max_height = if screen_height > 0 {
        screen_height.saturating_sub(MENU_BOTTOM_MARGIN * 2)
    } else {
        600
    };
    scroll.set_max_content_height(max_height.max(1));
    scroll.set_child(Some(&menu));
    window.set_child(Some(&scroll));

    let root_id = match &item.menu {
        MenuNode::Menu { id, .. } => Some(*id),
        _ => None,
    };
    menu_open.set(true);
    set_expanded(true);
    if let Some(id) = root_id
        && let Err(error) = host.borrow_mut().menu_opened(name, id)
    {
        eprintln!("Muon could not open tray menu {name}: {error}");
    }
    {
        let host = host.clone();
        let name = name.to_string();
        let menu_open = menu_open.clone();
        let pointer_inside = pointer_inside.clone();
        let set_expanded = set_expanded.clone();
        window.connect_close_request(move |_| {
            menu_open.set(false);
            if !pointer_inside.get() {
                set_expanded(false);
            }
            if let Some(id) = root_id
                && let Err(error) = host.borrow_mut().menu_closed(&name, id)
            {
                eprintln!("Muon could not close tray menu {name}: {error}");
            }
            glib::Propagation::Proceed
        });
    }
    let keys = gtk::EventControllerKey::new();
    {
        let window = window.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if let Some(window) = window.upgrade() {
                    window.close();
                }
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    window.add_controller(keys);
    window.present();
}

fn menu_contents(
    node: &MenuNode,
    item_name: &str,
    host: &SharedHost,
    root_window: &glib::WeakRef<gtk::ApplicationWindow>,
    icon_theme: &gtk::IconTheme,
) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 4);
    content.add_css_class("tray-menu");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    header.set_size_request(-1, 28);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    header.append(&spacer);
    let close = gtk::Button::with_label("×");
    close.add_css_class("tray-menu-close");
    close.set_tooltip_text(Some("Close menu"));
    {
        let root_window = root_window.clone();
        close.connect_clicked(move |_| {
            if let Some(window) = root_window.upgrade() {
                window.close();
            }
        });
    }
    header.append(&close);
    content.append(&header);
    if let MenuNode::Menu { children, .. } = node {
        for child in children {
            append_menu_node(&content, child, item_name, host, root_window, icon_theme);
        }
    }
    content
}

fn append_menu_node(
    content: &gtk::Box,
    node: &MenuNode,
    item_name: &str,
    host: &SharedHost,
    root_window: &glib::WeakRef<gtk::ApplicationWindow>,
    icon_theme: &gtk::IconTheme,
) {
    match node {
        MenuNode::Empty => {}
        MenuNode::Separator { visible, .. } => {
            if *visible {
                content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
        }
        MenuNode::Menu {
            id,
            label,
            enabled,
            visible,
            children,
        } => {
            if !visible {
                return;
            }
            let submenu = gtk::MenuButton::new();
            submenu.set_label(label);
            submenu.set_halign(gtk::Align::Fill);
            submenu.set_hexpand(true);
            submenu.set_sensitive(*enabled);
            submenu.add_css_class("tray-menu-item");

            let popover = gtk::Popover::new();
            popover.set_position(gtk::PositionType::Right);
            popover.set_has_arrow(false);
            let nested = menu_contents(
                &MenuNode::Menu {
                    id: *id,
                    label: label.clone(),
                    enabled: *enabled,
                    visible: *visible,
                    children: children.clone(),
                },
                item_name,
                host,
                root_window,
                icon_theme,
            );
            popover.set_child(Some(&nested));
            {
                let host = host.clone();
                let name = item_name.to_string();
                let id = *id;
                popover.connect_show(move |_| {
                    if let Err(error) = host.borrow_mut().menu_opened(&name, id) {
                        eprintln!("Muon could not open tray submenu {name}: {error}");
                    }
                });
            }
            {
                let host = host.clone();
                let name = item_name.to_string();
                let id = *id;
                popover.connect_closed(move |_| {
                    if let Err(error) = host.borrow_mut().menu_closed(&name, id) {
                        eprintln!("Muon could not close tray submenu {name}: {error}");
                    }
                });
            }
            submenu.set_popover(Some(&popover));
            content.append(&submenu);
        }
        MenuNode::Item {
            id,
            label,
            enabled,
            visible,
            icon_name,
            toggle_type,
            toggle_state,
            ..
        } => {
            if !visible {
                return;
            }
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if *toggle_type != ToggleType::None {
                let mark = match toggle_state {
                    ToggleState::On if *toggle_type == ToggleType::Checkmark => "✓",
                    ToggleState::On => "●",
                    _ => " ",
                };
                let mark = gtk::Label::new(Some(mark));
                mark.set_width_chars(2);
                row.append(&mark);
            }
            if !icon_name.is_empty() && icon_theme.has_icon(icon_name) {
                let icon = gtk::Image::from_icon_name(icon_name);
                icon.set_pixel_size(16);
                row.append(&icon);
            }
            let label = gtk::Label::new(Some(label));
            label.set_halign(gtk::Align::Start);
            label.set_hexpand(true);
            row.append(&label);

            let button = gtk::Button::new();
            button.set_child(Some(&row));
            button.set_sensitive(*enabled);
            button.add_css_class("tray-menu-item");
            {
                let host = host.clone();
                let item_name = item_name.to_string();
                let id = *id;
                let root_window = root_window.clone();
                button.connect_clicked(move |_| {
                    if let Err(error) = host.borrow_mut().menu_clicked(&item_name, id) {
                        eprintln!("Muon could not activate tray menu item {item_name}: {error}");
                    }
                    if let Some(window) = root_window.upgrade() {
                        window.close();
                    }
                });
            }
            content.append(&button);
        }
    }
}
