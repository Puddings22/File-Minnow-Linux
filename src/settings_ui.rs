//! Real modal GTK Options dialog. All edits are staged until Apply/OK.
use crate::config::{self, Bookmark, ColorRule, Filter, RawPath, RootConfig, Schedule, Settings};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub struct OptionsWindow {
    pub dialog: gtk::Dialog,
    pub draft: Rc<RefCell<Settings>>,
    pub error_label: gtk::Label,
    /// "Start at login": desktop state (an autostart entry), not a setting.
    pub autostart: Rc<Cell<bool>>,
    body: gtk::Notebook,
}
impl OptionsWindow {
    pub fn new(parent: &gtk::Window, settings: Settings, record: impl Fn(bool) + 'static) -> Self {
        let dialog = gtk::Dialog::with_buttons(
            Some("File Minnow Options"),
            Some(parent),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Apply", gtk::ResponseType::Apply),
                ("OK", gtk::ResponseType::Ok),
            ],
        );
        dialog.set_default_size(680, 510);
        dialog.set_resizable(true);
        dialog.set_default_response(gtk::ResponseType::Ok);
        let draft = Rc::new(RefCell::new(settings));
        let body = gtk::Notebook::new();
        body.set_margin_start(8);
        body.set_margin_end(8);
        body.set_margin_top(8);
        dialog.content_area().pack_start(&body, true, true, 0);
        let error_label = gtk::Label::new(None);
        error_label.set_line_wrap(true);
        error_label.set_xalign(0.);
        error_label.set_margin_start(12);
        error_label.set_margin_end(12);
        error_label.set_margin_top(4);
        dialog
            .content_area()
            .pack_end(&error_label, false, false, 4);
        let record: Rc<dyn Fn(bool)> = Rc::new(record);
        // While a shortcut is being recorded, every key belongs to the recorder.
        let recording = Rc::new(Cell::new(false));
        let autostart = Rc::new(Cell::new(crate::file_ops::autostart_enabled()));
        body.append_page(
            &folders(&dialog, draft.clone(), error_label.clone()),
            Some(&gtk::Label::new(Some("Folders"))),
        );
        body.append_page(
            &exclusions(&dialog, draft.clone()),
            Some(&gtk::Label::new(Some("Exclusions"))),
        );
        body.append_page(
            &file_types(draft.clone(), error_label.clone()),
            Some(&gtk::Label::new(Some("File Types"))),
        );
        body.append_page(
            &search(draft.clone()),
            Some(&gtk::Label::new(Some("Search"))),
        );
        body.append_page(
            &named_queries(
                draft.clone(),
                "Filters add a search of your own to the drop-down beside the search box. The filter's search is combined with whatever you type, like the built-in Picture or Document filters.",
                "New filter",
                Rc::new(|s: &Settings| {
                    s.ui.filters
                        .iter()
                        .map(|f| (f.name.clone(), f.query.clone()))
                        .collect()
                }),
                Rc::new(|s: &mut Settings, pairs: Vec<(String, String)>| {
                    s.ui.filters = pairs
                        .into_iter()
                        .map(|(name, query)| Filter { name, query })
                        .collect();
                }),
            ),
            Some(&gtk::Label::new(Some("Filters"))),
        );
        body.append_page(
            &named_queries(
                draft.clone(),
                "Bookmarks are saved searches, opened from the Bookmarks menu.",
                "New bookmark",
                Rc::new(|s: &Settings| {
                    s.bookmarks
                        .iter()
                        .map(|b| (b.name.clone(), b.query.clone()))
                        .collect()
                }),
                Rc::new(|s: &mut Settings, pairs: Vec<(String, String)>| {
                    s.bookmarks = pairs
                        .into_iter()
                        .map(|(name, query)| Bookmark { name, query })
                        .collect();
                }),
            ),
            Some(&gtk::Label::new(Some("Bookmarks"))),
        );
        body.append_page(
            &colors(draft.clone()),
            Some(&gtk::Label::new(Some("Colours"))),
        );
        body.append_page(
            &keyboard(
                draft.clone(),
                record.clone(),
                recording.clone(),
                error_label.clone(),
            ),
            Some(&gtk::Label::new(Some("Keyboard"))),
        );
        body.append_page(
            &appearance(draft.clone(), autostart.clone()),
            Some(&gtk::Label::new(Some("Interface"))),
        );
        let key_dialog = dialog.clone();
        let capturing = recording.clone();
        dialog.connect_key_press_event(move |_, event| {
            if capturing.get() {
                return glib::Propagation::Proceed;
            }
            if event.keyval() == gdk::keys::constants::Escape {
                key_dialog.response(gtk::ResponseType::Cancel);
                return glib::Propagation::Stop;
            }
            if event.state().contains(gdk::ModifierType::CONTROL_MASK)
                && event.keyval() == gdk::keys::constants::Return
            {
                key_dialog.response(gtk::ResponseType::Ok);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.connect_destroy(move |_| record(false));
        Self {
            dialog,
            draft,
            error_label,
            autostart,
            body,
        }
    }
    pub fn sensitive(&self, value: bool) {
        self.body.set_sensitive(value);
        self.dialog
            .set_response_sensitive(gtk::ResponseType::Apply, value);
        self.dialog
            .set_response_sensitive(gtk::ResponseType::Ok, value);
    }
    pub fn saved(&self, settings: &Settings) {
        self.draft.borrow_mut().revision = settings.revision;
        self.error_label.set_text("");
    }
    pub fn error(&self, error: &str) {
        self.error_label.set_text(error);
    }
    /// Switches to the tab with this label.
    pub fn select_tab(&self, name: &str) {
        for i in 0..self.body.n_pages() {
            let label = self
                .body
                .nth_page(Some(i))
                .and_then(|page| self.body.tab_label_text(&page));
            if label.as_deref() == Some(name) {
                self.body.set_current_page(Some(i));
            }
        }
    }
}
type Pairs = Vec<(String, String)>;
type PairsSetter = Rc<dyn Fn(&mut Settings, Pairs)>;
/// A tab editing a list of (name, search) pairs: filters and bookmarks.
fn named_queries(
    draft: Rc<RefCell<Settings>>,
    help: &str,
    new_name: &str,
    get: Rc<dyn Fn(&Settings) -> Pairs>,
    set: PairsSetter,
) -> gtk::Box {
    let page = page();
    page.pack_start(&caption(help), false, false, 0);
    let store = gtk::ListStore::new(&[String::static_type(), String::static_type()]);
    for (name, query) in get(&draft.borrow()) {
        store.insert_with_values(None, &[(0, &name), (1, &query)]);
    }
    let tree = gtk::TreeView::with_model(&store);
    for (title, column) in [("Name", 0), ("Search", 1)] {
        let cell = gtk::CellRendererText::new();
        cell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
        let view = gtk::TreeViewColumn::new();
        view.set_title(title);
        view.set_resizable(true);
        view.set_expand(column == 1);
        if column == 0 {
            view.set_min_width(140);
        }
        gtk::prelude::TreeViewColumnExt::pack_start(&view, &cell, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&view, &cell, "text", column);
        tree.append_column(&view);
    }
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_shadow_type(gtk::ShadowType::In);
    scroll.set_min_content_height(160);
    scroll.add(&tree);
    page.pack_start(&scroll, true, true, 0);
    let grid = gtk::Grid::new();
    grid.set_column_spacing(8);
    grid.set_row_spacing(6);
    let name = gtk::Entry::new();
    let query = gtk::Entry::new();
    query.set_placeholder_text(Some("A search, e.g. ext:psd;xcf or dm:today pic:"));
    for (row, label, entry) in [(0, "Name:", &name), (1, "Search:", &query)] {
        grid.attach(&caption(label), 0, row, 1, 1);
        entry.set_hexpand(true);
        grid.attach(entry, 1, row, 1, 1);
    }
    grid.set_sensitive(false);
    page.pack_start(&grid, false, false, 0);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let add = gtk::Button::with_label("Add");
    let remove = gtk::Button::with_label("Remove");
    buttons.pack_start(&add, false, false, 0);
    buttons.pack_start(&remove, false, false, 0);
    page.pack_start(&buttons, false, false, 0);
    let loading = Rc::new(Cell::new(false));
    let selected_row = |tree: &gtk::TreeView| chosen(tree);
    // Writes the list back into the draft from the store (the store is the
    // editing state; the draft is what Apply saves).
    let commit: Rc<dyn Fn()> = {
        let store = store.clone();
        let draft = draft.clone();
        let set = set.clone();
        Rc::new(move || {
            let mut pairs = Vec::new();
            if let Some(iter) = store.iter_first() {
                loop {
                    let name = store.value(&iter, 0).get::<String>().unwrap_or_default();
                    let query = store.value(&iter, 1).get::<String>().unwrap_or_default();
                    pairs.push((name, query));
                    if !store.iter_next(&iter) {
                        break;
                    }
                }
            }
            set(&mut draft.borrow_mut(), pairs);
        })
    };
    {
        let store = store.clone();
        let grid = grid.clone();
        let name = name.clone();
        let query = query.clone();
        let loading = loading.clone();
        tree.selection().connect_changed(move |s| {
            loading.set(true);
            match s.selected() {
                Some((_, iter)) => {
                    grid.set_sensitive(true);
                    name.set_text(&store.value(&iter, 0).get::<String>().unwrap_or_default());
                    query.set_text(&store.value(&iter, 1).get::<String>().unwrap_or_default());
                }
                None => {
                    grid.set_sensitive(false);
                    name.set_text("");
                    query.set_text("");
                }
            }
            loading.set(false);
        });
    }
    for (entry, column) in [(&name, 0_u32), (&query, 1)] {
        let store = store.clone();
        let tree = tree.clone();
        let loading = loading.clone();
        let commit = commit.clone();
        entry.connect_changed(move |e| {
            if loading.get() {
                return;
            }
            if let Some((_, iter)) = tree.selection().selected() {
                store.set_value(&iter, column, &e.text().to_string().to_value());
                commit();
            }
        });
    }
    {
        let store = store.clone();
        let tree = tree.clone();
        let name_entry = name.clone();
        let new_name = new_name.to_owned();
        let commit = commit.clone();
        add.connect_clicked(move |_| {
            let iter = store.insert_with_values(None, &[(0, &new_name), (1, &"")]);
            tree.selection().select_iter(&iter);
            commit();
            name_entry.grab_focus();
            name_entry.select_region(0, -1);
        });
    }
    {
        let tree = tree.clone();
        remove.connect_clicked(move |_| {
            if selected_row(&tree).is_some()
                && let Some((_, iter)) = tree.selection().selected()
            {
                store.remove(&iter);
                commit();
            }
        });
    }
    let _ = get;
    page
}
/// `#rrggbb`, as the settings and GTK write it.
fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
/// The list of colour rules: each row shows its search in its colours.
fn fill_colors(store: &gtk::ListStore, rules: &[ColorRule]) {
    store.clear();
    for rule in rules {
        store.insert_with_values(
            None,
            &[
                (0, &rule.query),
                (1, &rule.text_color().map(hex)),
                (2, &rule.background_color().map(hex)),
            ],
        );
    }
}
fn colors(draft: Rc<RefCell<Settings>>) -> gtk::Box {
    /// Text colours for new rules, about as readable on a light theme as
    /// on a dark one, and a background to start from.
    const NEW: [&str; 5] = ["#ec3b43", "#2e9b50", "#3584e4", "#d46a10", "#ad5fc9"];
    const BACKGROUND: &str = "#f9f06b";
    let page = page();
    page.pack_start(
        &caption("Results that match a search are shown in its colours, for example ext:pdf in red. When several match, the one highest in the list counts."),
        false,
        false,
        0,
    );
    // Search, text colour, background colour; the rules are in the draft.
    let store = gtk::ListStore::new(&[
        String::static_type(),
        String::static_type(),
        String::static_type(),
    ]);
    fill_colors(&store, &draft.borrow().ui.color_rules);
    let tree = gtk::TreeView::with_model(&store);
    tree.set_headers_visible(false);
    let cell = gtk::CellRendererText::new();
    cell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
    let column = gtk::TreeViewColumn::new();
    gtk::prelude::TreeViewColumnExt::pack_start(&column, &cell, true);
    for (property, from) in [("text", 0), ("foreground", 1), ("cell-background", 2)] {
        gtk::prelude::TreeViewColumnExt::add_attribute(&column, &cell, property, from);
    }
    tree.append_column(&column);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_shadow_type(gtk::ShadowType::In);
    scroll.set_min_content_height(160);
    scroll.add(&tree);
    page.pack_start(&scroll, true, true, 0);
    let grid = gtk::Grid::new();
    grid.set_column_spacing(8);
    grid.set_row_spacing(6);
    let query = gtk::Entry::new();
    query.set_placeholder_text(Some("A search, e.g. ext:pdf or size:>1gb or dm:today"));
    query.set_hexpand(true);
    grid.attach(&caption("Search:"), 0, 0, 1, 1);
    grid.attach(&query, 1, 0, 1, 1);
    let parts = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let part = |label, title| {
        let check = gtk::CheckButton::with_label(label);
        let button = gtk::ColorButton::new();
        button.set_title(title);
        button.set_size_request(64, -1);
        button.set_margin_end(16);
        parts.pack_start(&check, false, false, 0);
        parts.pack_start(&button, false, false, 0);
        (check, button)
    };
    let text = part("Text colour", "Text Colour");
    let background = part("Background", "Background Colour");
    grid.attach(&parts, 1, 1, 1, 1);
    grid.set_sensitive(false);
    page.pack_start(&grid, false, false, 0);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let [add, remove, up, down] = ["Add", "Remove", "Move Up", "Move Down"].map(|label| {
        let button = gtk::Button::with_label(label);
        buttons.pack_start(&button, false, false, 0);
        button
    });
    page.pack_start(&buttons, false, false, 0);
    // Set while the fields are filled from the selected rule.
    let loading = Rc::new(Cell::new(false));
    // Shows the list again with this rule selected. The draft is not
    // borrowed while the list changes (see `fill_roots`).
    let show: Rc<dyn Fn(usize)> = {
        let (draft, store, tree) = (draft.clone(), store.clone(), tree.clone());
        Rc::new(move |select| {
            let rules = draft.borrow().ui.color_rules.clone();
            fill_colors(&store, &rules);
            if !rules.is_empty() {
                let row = gtk::TreePath::from_indicesv(&[select.min(rules.len() - 1) as i32]);
                tree.selection().select_path(&row);
                tree.scroll_to_cell(Some(&row), None::<&gtk::TreeViewColumn>, false, 0., 0.);
            }
        })
    };
    {
        let (draft, loading, grid, query) =
            (draft.clone(), loading.clone(), grid.clone(), query.clone());
        let (text, background) = (text.clone(), background.clone());
        let (remove, up, down) = (remove.clone(), up.clone(), down.clone());
        let changed = move |tree: &gtk::TreeView| {
            let at = chosen(tree);
            let (rule, count) = {
                let rules = &draft.borrow().ui.color_rules;
                (at.and_then(|i| rules.get(i).cloned()), rules.len())
            };
            grid.set_sensitive(rule.is_some());
            remove.set_sensitive(rule.is_some());
            up.set_sensitive(at.is_some_and(|i| i > 0));
            down.set_sensitive(at.is_some_and(|i| i + 1 < count));
            let rule = rule.unwrap_or_default();
            loading.set(true);
            query.set_text(&rule.query);
            for ((check, button), color, first) in [
                (&text, &rule.text, NEW[0]),
                (&background, &rule.background, BACKGROUND),
            ] {
                check.set_active(color.is_some());
                button.set_sensitive(color.is_some());
                // The button of an unticked colour shows what ticking gives.
                if let Ok(color) = gdk::RGBA::parse(color.as_deref().unwrap_or(first)) {
                    button.set_rgba(&color);
                }
            }
            loading.set(false);
        };
        changed(&tree);
        let tree = tree.clone();
        tree.clone()
            .selection()
            .connect_changed(move |_| changed(&tree));
    }
    // Changes the selected rule from the fields, in the draft and the list.
    let edit: Rc<dyn Fn()> = {
        let (draft, store, tree) = (draft.clone(), store.clone(), tree.clone());
        let query = query.clone();
        let (text, background) = (text.clone(), background.clone());
        Rc::new(move || {
            if loading.get() {
                return;
            }
            let Some((at, (_, iter))) = chosen(&tree).zip(tree.selection().selected()) else {
                return;
            };
            let color = |(check, button): &(gtk::CheckButton, gtk::ColorButton)| {
                button.set_sensitive(check.is_active());
                let rgba = button.rgba();
                let part = |v: f64| (v.clamp(0., 1.) * 255.).round() as u8;
                check
                    .is_active()
                    .then(|| hex([rgba.red(), rgba.green(), rgba.blue()].map(part)))
            };
            let rule = ColorRule {
                query: query.text().into(),
                text: color(&text),
                background: color(&background),
            };
            if let Some(old) = draft.borrow_mut().ui.color_rules.get_mut(at) {
                *old = rule.clone();
            }
            store.set(
                &iter,
                &[
                    (0, &rule.query),
                    (1, &rule.text_color().map(hex)),
                    (2, &rule.background_color().map(hex)),
                ],
            );
        })
    };
    {
        let edit = edit.clone();
        query.connect_changed(move |_| edit());
    }
    for (check, button) in [text, background] {
        let changed = edit.clone();
        check.connect_toggled(move |_| changed());
        let changed = edit.clone();
        button.connect_color_set(move |_| changed());
    }
    {
        let (draft, show) = (draft.clone(), show.clone());
        add.connect_clicked(move |_| {
            let last = {
                let rules = &mut draft.borrow_mut().ui.color_rules;
                rules.push(ColorRule {
                    text: Some(NEW[rules.len() % NEW.len()].into()),
                    ..Default::default()
                });
                rules.len() - 1
            };
            show(last);
            query.grab_focus();
        });
    }
    {
        let (draft, show, tree) = (draft.clone(), show.clone(), tree.clone());
        remove.connect_clicked(move |_| {
            if let Some(at) = chosen(&tree) {
                draft.borrow_mut().ui.color_rules.remove(at);
                show(at);
            }
        });
    }
    for (button, by) in [(up, -1_isize), (down, 1)] {
        let (draft, show, tree) = (draft.clone(), show.clone(), tree.clone());
        button.connect_clicked(move |_| {
            let Some(at) = chosen(&tree) else { return };
            let to = at.wrapping_add_signed(by);
            if to < draft.borrow().ui.color_rules.len() {
                draft.borrow_mut().ui.color_rules.swap(at, to);
                show(to);
            }
        });
    }
    page
}
fn page() -> gtk::Box {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.set_margin_start(12);
    page.set_margin_end(12);
    page.set_margin_top(12);
    page.set_margin_bottom(12);
    page
}
fn caption(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.);
    label.set_line_wrap(true);
    label
}
fn list() -> (gtk::ScrolledWindow, gtk::TreeView, gtk::ListStore) {
    let store = gtk::ListStore::new(&[String::static_type()]);
    let tree = gtk::TreeView::with_model(&store);
    tree.set_headers_visible(false);
    let column = gtk::TreeViewColumn::new();
    let cell = gtk::CellRendererText::new();
    cell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
    gtk::prelude::TreeViewColumnExt::pack_start(&column, &cell, true);
    gtk::prelude::TreeViewColumnExt::add_attribute(&column, &cell, "text", 0);
    tree.append_column(&column);
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
    scroll.set_shadow_type(gtk::ShadowType::In);
    scroll.set_min_content_height(140);
    scroll.add(&tree);
    (scroll, tree, store)
}
fn chosen(tree: &gtk::TreeView) -> Option<usize> {
    let (model, iter) = tree.selection().selected()?;
    model.path(&iter)?.indices().first().map(|i| *i as usize)
}
/// Shows the draft's folders. Every change to the list may change the
/// selection, whose handler reads the draft at once, so the labels are
/// collected first and the draft is not borrowed while the list changes.
fn fill_roots(store: &gtk::ListStore, draft: &RefCell<Settings>) {
    let label = |r: &RootConfig| match &r.list {
        Some(list) => format!(
            "{}   (file list {})",
            r.path.display(),
            list.file
                .path()
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        ),
        None => r.path.display(),
    };
    let labels: Vec<String> = draft.borrow().index.roots.iter().map(label).collect();
    store.clear();
    for label in &labels {
        store.insert_with_values(None, &[(0, label)]);
    }
}
/// Asks which part of a file list's paths stands for which local folder,
/// then adds the list as a folder of the index.
fn add_file_list(parent: &gtk::Dialog, done: impl Fn(RootConfig) + 'static) {
    let chooser = gtk::FileChooserDialog::with_buttons(
        Some("Add File List"),
        Some(parent),
        gtk::FileChooserAction::Open,
        &[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Next", gtk::ResponseType::Accept),
        ],
    );
    chooser.set_modal(true);
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Everything file lists (EFU)"));
    filter.add_pattern("*.efu");
    filter.add_pattern("*.EFU");
    chooser.add_filter(filter);
    let parent = parent.clone();
    let done: Rc<dyn Fn(RootConfig)> = Rc::new(done);
    chooser.connect_response(move |chooser, response| {
        let file = (response == gtk::ResponseType::Accept)
            .then(|| chooser.filename())
            .flatten();
        crate::desktop::close(chooser);
        let Some(file) = file else {
            return;
        };
        let records = std::fs::read(&file)
            .map_err(anyhow::Error::from)
            .and_then(|data| {
                crate::efu::read(&data, file.parent().unwrap_or(std::path::Path::new("/")))
            });
        let from = match records {
            Ok(records) => crate::efu::common_folder(&records),
            Err(e) => {
                let dialog = gtk::MessageDialog::new(
                    Some(&parent),
                    gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
                    gtk::MessageType::Error,
                    gtk::ButtonsType::Close,
                    &format!("Cannot read {}: {e}", file.display()),
                );
                dialog.connect_response(|d, _| crate::desktop::close(d));
                dialog.show();
                return;
            }
        };
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "list".into());
        let to = if from.starts_with('/') {
            from.clone()
        } else {
            glib::home_dir()
                .join("File Lists")
                .join(&stem)
                .to_string_lossy()
                .into_owned()
        };
        let ask = gtk::Dialog::with_buttons(
            Some("Add File List"),
            Some(&parent),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            &[
                ("Cancel", gtk::ResponseType::Cancel),
                ("Add", gtk::ResponseType::Ok),
            ],
        );
        ask.set_default_response(gtk::ResponseType::Ok);
        ask.set_default_width(560);
        let content = ask.content_area();
        content.set_spacing(6);
        content.set_margin_start(12);
        content.set_margin_end(12);
        content.set_margin_top(12);
        content.pack_start(
            &caption("The listed files appear under a folder of this computer, like a mounted share or a drive kept elsewhere. They are greyed while that folder is not there."),
            false,
            false,
            0,
        );
        let grid = gtk::Grid::new();
        grid.set_row_spacing(6);
        grid.set_column_spacing(8);
        let from_entry = gtk::Entry::new();
        from_entry.set_text(&from);
        from_entry.set_hexpand(true);
        let to_entry = gtk::Entry::new();
        to_entry.set_text(&to);
        to_entry.set_activates_default(true);
        grid.attach(&caption("Paths in the list that start with"), 0, 0, 1, 1);
        grid.attach(&from_entry, 1, 0, 1, 1);
        grid.attach(&caption("appear under this folder"), 0, 1, 1, 1);
        grid.attach(&to_entry, 1, 1, 1, 1);
        content.pack_start(&grid, false, false, 0);
        let error = caption("");
        content.pack_start(&error, false, false, 0);
        ask.show_all();
        ask.connect_response({
            let done = done.clone();
            move |ask, response| {
                if response != gtk::ResponseType::Ok {
                    crate::desktop::close(ask);
                    return;
                }
                let to = std::path::PathBuf::from(to_entry.text().trim());
                if !to.is_absolute() || to == std::path::Path::new("/") {
                    error.set_text("Choose a folder such as /mnt/nas (a full path).");
                    return;
                }
                done(RootConfig::for_list(&file, from_entry.text().trim(), &to));
                crate::desktop::close(ask);
            }
        });
    });
    chooser.show_all();
}
fn chooser(parent: &gtk::Dialog, title: &str, done: impl Fn(Vec<std::path::PathBuf>) + 'static) {
    let dialog = gtk::FileChooserDialog::with_buttons(
        Some(title),
        Some(parent),
        gtk::FileChooserAction::SelectFolder,
        &[
            ("Cancel", gtk::ResponseType::Cancel),
            ("Select", gtk::ResponseType::Accept),
        ],
    );
    dialog.set_modal(true);
    dialog.set_select_multiple(true);
    if crate::file_ops::confined()
        && let Some(home) = crate::file_ops::real_home()
    {
        dialog.set_current_folder(home);
    }
    dialog.connect_response(move |d, r| {
        if r == gtk::ResponseType::Accept {
            done(d.filenames());
        }
        crate::desktop::close(d);
    });
    dialog.show_all();
}
fn folders(dialog: &gtk::Dialog, draft: Rc<RefCell<Settings>>, error: gtk::Label) -> gtk::Box {
    let page = page();
    page.pack_start(&caption("Folders to index"), false, false, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let (scroll, tree, store) = list();
    fill_roots(&store, &draft);
    row.pack_start(&scroll, true, true, 0);
    let buttons = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let add = gtk::Button::with_label("Add Folder…");
    let add_list = gtk::Button::with_label("Add File List…");
    add_list.set_tooltip_text(Some(
        "Index an Everything file list (.efu), such as one made on a server with “file-minnow search --efu”, or a catalogue of a drive you keep elsewhere.",
    ));
    let remove = gtk::Button::with_label("Remove");
    buttons.pack_start(&add, false, false, 0);
    buttons.pack_start(&add_list, false, false, 0);
    buttons.pack_start(&remove, false, false, 0);
    row.pack_start(&buttons, false, false, 0);
    page.pack_start(&row, true, true, 0);
    let policy = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let enabled = gtk::CheckButton::with_label("Include this folder in the index");
    let recursive = gtk::CheckButton::with_label("Include subfolders");
    let monitor = gtk::CheckButton::with_label("Monitor changes");
    let keep = gtk::CheckButton::with_label(
        "Keep its files in the index while it is unavailable (unplugged drive, unmounted share)",
    );
    for button in [&enabled, &recursive, &monitor, &keep] {
        policy.pack_start(button, false, false, 0);
    }
    let schedule = gtk::ComboBoxText::new();
    for (id, label) in [
        ("interval", "Rescan at intervals"),
        ("daily", "Rescan daily"),
        ("never", "Rescan manually only"),
    ] {
        schedule.append(Some(id), label);
    }
    // Interval is edited in minutes; the stored schedule keeps seconds.
    let interval = gtk::SpinButton::with_range(1., 525_600., 5.);
    interval.set_numeric(true);
    let hour = gtk::SpinButton::with_range(0., 23., 1.);
    let minute = gtk::SpinButton::with_range(0., 59., 1.);
    let timing = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    timing.pack_start(&schedule, false, false, 0);
    // Only the controls for the chosen schedule are shown.
    let every = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    every.pack_start(&caption("every"), false, false, 0);
    every.pack_start(&interval, false, false, 0);
    every.pack_start(&caption("minutes"), false, false, 0);
    let daily = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    daily.pack_start(&caption("at"), false, false, 0);
    daily.pack_start(&hour, false, false, 0);
    daily.pack_start(&caption(":"), false, false, 0);
    daily.pack_start(&minute, false, false, 0);
    for group in [&every, &daily] {
        group.show_all();
        group.set_no_show_all(true);
        timing.pack_start(group, false, false, 0);
    }
    policy.pack_start(&timing, false, false, 0);
    page.pack_start(&policy, false, false, 0);
    let network_hint = caption("");
    network_hint.set_no_show_all(true);
    page.pack_start(&network_hint, false, false, 0);
    let removable = gtk::CheckButton::with_label(
        "Index removable drives when they are plugged in (their files stay searchable while unplugged)",
    );
    removable.set_active(draft.borrow().index.removable_drives);
    {
        let d = draft.clone();
        removable.connect_toggled(move |b| d.borrow_mut().index.removable_drives = b.is_active());
    }
    page.pack_start(&removable, false, false, 4);
    page.pack_start(&caption("Folder changes take effect when you choose Apply or OK. Removing a folder never deletes its files."),false,false,0);
    let selected = Rc::new(Cell::new(None::<usize>));
    let loading = Rc::new(Cell::new(false));
    policy.set_sensitive(false);
    {
        let draft = draft.clone();
        let selected = selected.clone();
        let loading = loading.clone();
        let policy = policy.clone();
        let enabled = enabled.clone();
        let recursive = recursive.clone();
        let monitor = monitor.clone();
        let keep = keep.clone();
        let schedule = schedule.clone();
        let interval = interval.clone();
        let hour = hour.clone();
        let minute = minute.clone();
        let network_hint = network_hint.clone();
        tree.selection().connect_changed(move |s| {
            loading.set(true);
            let index = s
                .selected()
                .and_then(|(model, iter)| model.path(&iter))
                .and_then(|p| p.indices().first().copied())
                .map(|v| v as usize);
            selected.set(index);
            if let Some(r) = index.and_then(|i| draft.borrow().index.roots.get(i).cloned()) {
                policy.set_sensitive(true);
                match crate::mounts::network_fs(&r.path.path()) {
                    Some(fs) => {
                        network_hint.set_text(&format!(
                            "Network folder ({fs}): changes made by other computers are only found by the scheduled rescan, so a short interval is recommended."
                        ));
                        network_hint.show();
                    }
                    None => network_hint.hide(),
                }
                enabled.set_active(r.enabled);
                recursive.set_active(r.recursive);
                monitor.set_active(r.monitor);
                // A file list is read, not walked or watched.
                recursive.set_sensitive(r.list.is_none());
                monitor.set_sensitive(r.list.is_none());
                keep.set_active(r.keep_offline);
                match r.schedule {
                    Schedule::Interval { seconds } => {
                        schedule.set_active_id(Some("interval"));
                        interval.set_value((seconds / 60).max(1) as f64);
                    }
                    Schedule::Daily { hour: h, minute: m } => {
                        schedule.set_active_id(Some("daily"));
                        hour.set_value(h as f64);
                        minute.set_value(m as f64);
                    }
                    Schedule::Never => {
                        schedule.set_active_id(Some("never"));
                    }
                }
            } else {
                policy.set_sensitive(false);
            }
            loading.set(false);
        });
    }
    for (button, field) in [(enabled, 0), (recursive, 1), (monitor, 2), (keep, 3)] {
        let draft = draft.clone();
        let selected = selected.clone();
        let loading = loading.clone();
        button.connect_toggled(move |b| {
            if !loading.get()
                && let Some(i) = selected.get()
                && let Some(root) = draft.borrow_mut().index.roots.get_mut(i)
            {
                match field {
                    0 => root.enabled = b.is_active(),
                    1 => root.recursive = b.is_active(),
                    2 => root.monitor = b.is_active(),
                    _ => root.keep_offline = b.is_active(),
                }
            }
        });
    }
    let update: Rc<dyn Fn()> = Rc::new({
        let draft = draft.clone();
        let selected = selected.clone();
        let loading = loading.clone();
        let schedule = schedule.clone();
        let interval = interval.clone();
        let hour = hour.clone();
        let minute = minute.clone();
        let every = every.clone();
        let daily = daily.clone();
        move || {
            let mode = schedule.active_id().unwrap_or_else(|| "interval".into());
            every.set_visible(mode == "interval");
            daily.set_visible(mode == "daily");
            if !loading.get()
                && let Some(i) = selected.get()
                && let Some(root) = draft.borrow_mut().index.roots.get_mut(i)
            {
                root.schedule = match mode.as_str() {
                    "daily" => Schedule::Daily {
                        hour: hour.value_as_int() as u32,
                        minute: minute.value_as_int() as u32,
                    },
                    "never" => Schedule::Never,
                    _ => Schedule::Interval {
                        seconds: interval.value() as u64 * 60,
                    },
                };
            }
        }
    });
    {
        let update = update.clone();
        schedule.connect_changed(move |_| update());
    }
    for spin in [interval, hour, minute] {
        let update = update.clone();
        spin.connect_value_changed(move |_| update());
    }
    {
        let dialog = dialog.clone();
        let draft = draft.clone();
        let store = store.clone();
        let tree = tree.clone();
        add.connect_clicked(move |_| {
            let draft = draft.clone();
            let store = store.clone();
            let error = error.clone();
            let tree = tree.clone();
            chooser(&dialog, "Add Folder", move |paths| {
                for path in paths {
                    let roots = &mut draft.borrow_mut().index.roots;
                    if !roots.iter().any(|r| r.path.path() == path) {
                        roots.push(RootConfig::for_folder(&path));
                    }
                }
                fill_roots(&store, &draft);
                error.set_text("");
                if let Some(iter) = store.iter_first() {
                    tree.selection().select_iter(&iter);
                }
            });
        });
    }
    {
        let dialog = dialog.clone();
        let draft = draft.clone();
        let store = store.clone();
        let tree = tree.clone();
        add_list.connect_clicked(move |_| {
            let (draft, store, tree) = (draft.clone(), store.clone(), tree.clone());
            add_file_list(&dialog, move |root| {
                let last = {
                    let roots = &mut draft.borrow_mut().index.roots;
                    roots.retain(|r| r.path != root.path);
                    roots.push(root);
                    roots.len() as i32 - 1
                };
                fill_roots(&store, &draft);
                tree.selection()
                    .select_path(&gtk::TreePath::from_indicesv(&[last]));
            });
        });
    }
    {
        let draft = draft.clone();
        let store = store.clone();
        let tree = tree.clone();
        remove.connect_clicked(move |_| {
            if let Some(i) = chosen(&tree) {
                draft.borrow_mut().index.roots.remove(i);
                fill_roots(&store, &draft);
                if let Some(iter) = store.iter_first() {
                    tree.selection().select_iter(&iter);
                }
            }
        });
    }
    // Select the first folder so its settings are visible straight away.
    if let Some(iter) = store.iter_first() {
        tree.selection().select_iter(&iter);
    }
    page
}
/// A list of folders in the draft settings with Add and Remove buttons.
fn folder_list(
    dialog: &gtk::Dialog,
    draft: &Rc<RefCell<Settings>>,
    chooser_title: &'static str,
    folders: fn(&mut Settings) -> &mut Vec<RawPath>,
) -> (gtk::ScrolledWindow, gtk::Box) {
    let (scroll, tree, store) = list();
    scroll.set_min_content_height(90);
    for path in folders(&mut draft.borrow_mut()).iter() {
        store.insert_with_values(None, &[(0, &path.display())]);
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let add = gtk::Button::with_label("Add Folder…");
    let remove = gtk::Button::with_label("Remove");
    row.pack_start(&add, false, false, 0);
    row.pack_start(&remove, false, false, 0);
    {
        let parent = dialog.clone();
        let d = draft.clone();
        let model = store.clone();
        add.connect_clicked(move |_| {
            let d = d.clone();
            let model = model.clone();
            chooser(&parent, chooser_title, move |paths| {
                for path in paths {
                    let raw = RawPath::new(&path);
                    folders(&mut d.borrow_mut()).push(raw.clone());
                    model.insert_with_values(None, &[(0, &raw.display())]);
                }
            });
        });
    }
    {
        let d = draft.clone();
        remove.connect_clicked(move |_| {
            if let Some(i) = chosen(&tree) {
                folders(&mut d.borrow_mut()).remove(i);
                if let Some((_, iter)) = tree.selection().selected() {
                    store.remove(&iter);
                }
            }
        });
    }
    (scroll, row)
}
fn exclusions(dialog: &gtk::Dialog, draft: Rc<RefCell<Settings>>) -> gtk::Box {
    let page = page();
    let hidden = gtk::CheckButton::with_label("Exclude hidden files and folders");
    hidden.set_active(draft.borrow().index.exclude_hidden);
    page.pack_start(&hidden, false, false, 0);
    {
        let d = draft.clone();
        hidden.connect_toggled(move |b| d.borrow_mut().index.exclude_hidden = b.is_active());
    }
    let snapshots = gtk::CheckButton::with_label("Skip snapshot and system image folders");
    snapshots.set_tooltip_text(Some(&format!(
        "They hold extra copies of other files: Timeshift, Snapper and ZFS snapshots, snap packages, the Nix store, Flatpak and Podman storage.\n\n{}\nand any folder named {}",
        config::SNAPSHOT_PATHS.join(", "),
        config::SNAPSHOT_FOLDERS.join(", ")
    )));
    snapshots.set_active(draft.borrow().index.exclude_snapshots);
    page.pack_start(&snapshots, false, false, 0);
    {
        let d = draft.clone();
        snapshots.connect_toggled(move |b| d.borrow_mut().index.exclude_snapshots = b.is_active());
    }
    page.pack_start(&caption("Excluded folders and files"), false, false, 0);
    let (scroll, row) = folder_list(dialog, &draft, "Exclude Folder", |s| {
        &mut s.index.excluded_folders
    });
    page.pack_start(&scroll, true, true, 0);
    page.pack_start(&row, false, false, 0);
    page.pack_start(
        &caption("Always index these folders, even inside an excluded or hidden folder"),
        false,
        false,
        0,
    );
    let (scroll, row) = folder_list(dialog, &draft, "Always Index Folder", |s| {
        &mut s.index.included_folders
    });
    page.pack_start(&scroll, true, true, 0);
    page.pack_start(&row, false, false, 0);
    for (title, include) in [
        (
            "Include only files (one pattern per line; empty includes all)",
            true,
        ),
        ("Exclude files (one pattern per line)", false),
    ] {
        page.pack_start(&caption(title), false, false, 0);
        let view = gtk::TextView::new();
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        let buffer = view.buffer().unwrap();
        buffer.set_text(&if include {
            draft.borrow().index.included_files.join("\n")
        } else {
            draft.borrow().index.excluded_files.join("\n")
        });
        let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
        scroll.set_min_content_height(48);
        scroll.set_shadow_type(gtk::ShadowType::In);
        scroll.add(&view);
        page.pack_start(&scroll, false, false, 0);
        let d = draft.clone();
        buffer.connect_changed(move |b| {
            let text = b
                .text(&b.start_iter(), &b.end_iter(), false)
                .unwrap_or_default();
            let patterns = text
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if include {
                d.borrow_mut().index.included_files = patterns;
            } else {
                d.borrow_mut().index.excluded_files = patterns;
            }
        });
    }
    page
}
/// Descriptions for default types the desktop's MIME database does not know.
fn known_type(ext: &str) -> &'static str {
    match ext {
        "gch" | "pch" => "Precompiled header",
        "lo" => "Libtool object",
        "rlib" => "Rust library",
        "rmeta" => "Rust metadata",
        "swp" | "swo" => "Vim swap file",
        "tmp" | "temp" => "Temporary file",
        _ => "",
    }
}
/// Excluded file types: a sorted list with the desktop's description of each
/// type, an entry to add one, and a way back to the defaults.
fn file_types(draft: Rc<RefCell<Settings>>, error: gtk::Label) -> gtk::Box {
    let page = page();
    let enabled = gtk::CheckButton::with_label("Exclude these file types from the index");
    enabled.set_active(draft.borrow().index.exclude_file_types);
    page.pack_start(&enabled, false, false, 0);
    page.pack_start(
        &caption("Files most people never search for: temporary files, partial downloads, editor swap files and compiler output. Folders are never excluded by type."),
        false,
        false,
        0,
    );
    let store = gtk::ListStore::new(&[String::static_type(), String::static_type()]);
    let tree = gtk::TreeView::with_model(&store);
    tree.selection().set_mode(gtk::SelectionMode::Multiple);
    for (title, column) in [("Type", 0), ("Description", 1)] {
        let cell = gtk::CellRendererText::new();
        if column == 1 {
            cell.set_property("ellipsize", gtk::pango::EllipsizeMode::End);
        }
        let view = gtk::TreeViewColumn::new();
        view.set_title(title);
        view.set_resizable(true);
        view.set_expand(column == 1);
        gtk::prelude::TreeViewColumnExt::pack_start(&view, &cell, true);
        gtk::prelude::TreeViewColumnExt::add_attribute(&view, &cell, "text", column);
        tree.append_column(&view);
    }
    let scroll = gtk::ScrolledWindow::new(None::<&gtk::Adjustment>, None::<&gtk::Adjustment>);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_shadow_type(gtk::ShadowType::In);
    scroll.set_min_content_height(180);
    scroll.add(&tree);
    page.pack_start(&scroll, true, true, 0);
    let fill = {
        let store = store.clone();
        let draft = draft.clone();
        let tree = tree.clone();
        Rc::new(move |select: Option<&str>| {
            let mut types = draft.borrow().index.excluded_file_types.clone();
            types.sort();
            store.clear();
            for ext in &types {
                let (kind, uncertain) =
                    crate::file_ops::guess_type(std::path::Path::new(&format!("file.{ext}")));
                let description = if uncertain && !crate::file_ops::known_type(&kind) {
                    known_type(ext).to_owned()
                } else {
                    gio::content_type_get_description(&kind).to_string()
                };
                store.insert_with_values(None, &[(0, &format!(".{ext}")), (1, &description)]);
            }
            if let Some(select) = select
                && let Some(i) = types.iter().position(|t| t == select)
            {
                let path = gtk::TreePath::from_indicesv(&[i as i32]);
                tree.selection().unselect_all();
                tree.selection().select_path(&path);
                tree.scroll_to_cell(Some(&path), None::<&gtk::TreeViewColumn>, false, 0., 0.);
            }
        })
    };
    fill(None);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let input = gtk::Entry::new();
    input.set_placeholder_text(Some("Type, e.g. bak or tar.gz"));
    input.set_width_chars(18);
    let add = gtk::Button::with_label("Add");
    let remove = gtk::Button::with_label("Remove");
    let defaults = gtk::Button::with_label("Restore Defaults");
    row.pack_start(&input, false, false, 0);
    row.pack_start(&add, false, false, 0);
    row.pack_start(&remove, false, false, 0);
    row.pack_end(&defaults, false, false, 0);
    page.pack_start(&row, false, false, 0);
    let controls: Vec<gtk::Widget> = vec![scroll.clone().upcast(), row.clone().upcast()];
    let sensitive = move |on: bool| controls.iter().for_each(|w| w.set_sensitive(on));
    sensitive(enabled.is_active());
    {
        let d = draft.clone();
        enabled.connect_toggled(move |b| {
            d.borrow_mut().index.exclude_file_types = b.is_active();
            sensitive(b.is_active());
        });
    }
    let add_type = {
        let d = draft.clone();
        let fill = fill.clone();
        let input = input.clone();
        move || {
            let text = input.text();
            let Some(ext) = config::normalize_file_type(&text) else {
                error.set_text(
                    "Enter a file type such as bak or tar.gz (letters, digits and dots).",
                );
                return;
            };
            error.set_text("");
            {
                let types = &mut d.borrow_mut().index.excluded_file_types;
                if !types.contains(&ext) {
                    types.push(ext.clone());
                }
            }
            input.set_text("");
            fill(Some(&ext));
        }
    };
    let add_type = Rc::new(add_type);
    {
        let add_type = add_type.clone();
        add.connect_clicked(move |_| add_type());
    }
    input.connect_activate(move |_| add_type());
    {
        let d = draft.clone();
        let fill = fill.clone();
        remove.connect_clicked(move |_| {
            let (paths, _) = tree.selection().selected_rows();
            let doomed: Vec<String> = paths
                .iter()
                .filter_map(|path| store.iter(path))
                .filter_map(|iter| store.value(&iter, 0).get::<String>().ok())
                .map(|t| t.trim_start_matches('.').to_owned())
                .collect();
            d.borrow_mut()
                .index
                .excluded_file_types
                .retain(|t| !doomed.contains(t));
            fill(None);
        });
    }
    {
        let d = draft.clone();
        defaults.connect_clicked(move |_| {
            d.borrow_mut().index.excluded_file_types = config::DEFAULT_EXCLUDED_FILE_TYPES
                .iter()
                .map(|s| (*s).to_owned())
                .collect();
            fill(None);
        });
    }
    page
}
fn search(draft: Rc<RefCell<Settings>>) -> gtk::Box {
    let page = page();
    page.pack_start(&caption("Search as you type"), false, false, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let delay = gtk::SpinButton::with_range(0., 1000., 5.);
    delay.set_value(draft.borrow().ui.search_delay_ms as f64);
    row.pack_start(&caption("Search delay:"), false, false, 0);
    row.pack_start(&delay, false, false, 0);
    row.pack_start(&caption("milliseconds"), false, false, 0);
    page.pack_start(&row, false, false, 0);
    {
        let d = draft.clone();
        delay.connect_value_changed(move |s| d.borrow_mut().ui.search_delay_ms = s.value() as u64);
    }
    let history =
        gtk::CheckButton::with_label("Keep a history of searches (Search → Recent Searches)");
    history.set_active(draft.borrow().ui.history_enabled);
    {
        let d = draft.clone();
        history.connect_toggled(move |b| d.borrow_mut().ui.history_enabled = b.is_active());
    }
    page.pack_start(&history, false, false, 6);
    let runs = gtk::CheckButton::with_label("Count how often files are opened (Run count column)");
    runs.set_active(draft.borrow().ui.run_counts_enabled);
    runs.set_tooltip_text(Some(
        "Only files opened from File Minnow are counted, and the counts stay on this computer. The View menu shows the column; Search → Clear Run Counts forgets the counts.",
    ));
    {
        let d = draft.clone();
        runs.connect_toggled(move |b| d.borrow_mut().ui.run_counts_enabled = b.is_active());
    }
    page.pack_start(&runs, false, false, 6);
    let empty = gtk::CheckButton::with_label("Show no results until you type a search");
    empty.set_active(draft.borrow().ui.hide_results_until_search);
    empty.set_tooltip_text(Some(
        "With an empty search box the result list stays empty. Choosing a type filter also counts as a search.",
    ));
    {
        let d = draft.clone();
        empty.connect_toggled(move |b| d.borrow_mut().ui.hide_results_until_search = b.is_active());
    }
    page.pack_start(&empty, false, false, 6);
    let fresh =
        gtk::CheckButton::with_label("Start with an empty search each time the window opens");
    fresh.set_active(draft.borrow().ui.clear_search_on_open);
    fresh.set_tooltip_text(Some(
        "When off, the last search stays in the box, selected, so typing replaces it. Earlier searches are always in Search → Recent Searches.",
    ));
    {
        let d = draft.clone();
        fresh.connect_toggled(move |b| d.borrow_mut().ui.clear_search_on_open = b.is_active());
    }
    page.pack_start(&fresh, false, false, 6);
    let inside = gtk::CheckButton::with_label("Open folders inside File Minnow");
    inside.set_active(draft.borrow().ui.open_folders_inside);
    inside.set_tooltip_text(Some(
        "Enter or a double-click on a folder lists what is in it, like a file manager. Backspace or Alt+Up goes to the parent folder, Alt+Left back. Open Containing Folder still opens the file manager.",
    ));
    {
        let d = draft.clone();
        inside.connect_toggled(move |b| d.borrow_mut().ui.open_folders_inside = b.is_active());
    }
    page.pack_start(&inside, false, false, 6);
    page.pack_start(&caption("Search is focused automatically whenever the window opens. Results update without fades, smooth-scroll effects or other transitions."),false,false,6);
    page.pack_start(&caption("Default matching ignores ASCII letter case. Use case: for case-sensitive matching, path: for paths, and < > to group terms. OR is evaluated before AND."),false,false,6);
    page
}
fn keyboard(
    draft: Rc<RefCell<Settings>>,
    record: Rc<dyn Fn(bool)>,
    recording: Rc<Cell<bool>>,
    error: gtk::Label,
) -> gtk::Box {
    let page = page();
    page.pack_start(&caption("Global show / hide shortcut"), false, false, 0);
    let entry = gtk::Entry::new();
    entry.set_editable(false);
    entry.set_text(&draft.borrow().ui.global_shortcut);
    entry.set_placeholder_text(Some("Click here and press a key combination"));
    page.pack_start(&entry, false, false, 0);
    page.pack_start(&caption("Click the field, then press the shortcut on your keyboard. Escape cancels recording. Backspace clears the shortcut. Apply saves the change. If nothing happens, the desktop already uses that combination (Cinnamon: Keyboard → Shortcuts)."),false,false,0);
    // Recording starts on a click (or Enter/Space on the focused field), never
    // on mere focus, so tabbing through the window leaves Escape free to close it.
    let arm: Rc<dyn Fn(&gtk::Entry)> = {
        let recording = recording.clone();
        let record = record.clone();
        Rc::new(move |e: &gtk::Entry| {
            recording.set(true);
            record(true);
            e.set_text("Press a key combination… (Escape cancels)");
        })
    };
    {
        let arm = arm.clone();
        entry.connect_button_press_event(move |e, _| {
            arm(e);
            glib::Propagation::Proceed
        });
    }
    {
        let recording = recording.clone();
        let record = record.clone();
        let d = draft.clone();
        entry.connect_focus_out_event(move |e, _| {
            if recording.replace(false) {
                e.set_text(&d.borrow().ui.global_shortcut);
                record(false);
            }
            glib::Propagation::Proceed
        });
    }
    {
        let recording = recording.clone();
        let record = record.clone();
        let d = draft.clone();
        entry.connect_key_press_event(move |e, event| {
            if !recording.get() {
                use gdk::keys::constants as key;
                let keyval = event.keyval();
                if [key::Return, key::KP_Enter, key::space].contains(&keyval) {
                    arm(e);
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            if event.is_modifier() {
                return glib::Propagation::Stop;
            }
            if event.keyval() == gdk::keys::constants::Escape {
                e.set_text(&d.borrow().ui.global_shortcut);
                recording.set(false);
                record(false);
                return glib::Propagation::Stop;
            }
            let mods = event.state();
            if event.keyval() == gdk::keys::constants::BackSpace
                && !(mods.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::MOD1_MASK
                        | gdk::ModifierType::SUPER_MASK,
                ))
            {
                d.borrow_mut().ui.global_shortcut.clear();
                e.set_text("");
                recording.set(false);
                record(false);
                error.set_text("");
                return glib::Propagation::Stop;
            }
            let mut parts = Vec::new();
            if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                parts.push("Ctrl".to_owned());
            }
            if mods.contains(gdk::ModifierType::MOD1_MASK) {
                parts.push("Alt".to_owned());
            }
            if mods.contains(gdk::ModifierType::SHIFT_MASK) {
                parts.push("Shift".to_owned());
            }
            if mods.intersects(gdk::ModifierType::SUPER_MASK | gdk::ModifierType::MOD4_MASK) {
                parts.push("Super".to_owned());
            }
            let name = event
                .keyval()
                .name()
                .map(|n| n.to_string())
                .unwrap_or_default();
            parts.push(match name.as_str() {
                "space" => "Space".into(),
                "Return" => "Enter".into(),
                s if s.len() == 1 => s.to_ascii_uppercase(),
                s => s.to_owned(),
            });
            let binding = parts.join("+");
            match crate::shortcuts::Chord::parse(&binding) {
                Ok(chord)
                    if chord.ctrl
                        || chord.alt
                        || chord.super_key
                        || (chord.key.len() > 1 && chord.key.starts_with('F')) =>
                {
                    d.borrow_mut().ui.global_shortcut = binding.clone();
                    e.set_text(&binding);
                    recording.set(false);
                    record(false);
                    error.set_text("");
                }
                Ok(_) => error.set_text("Use Ctrl, Alt or Super with a key, or a function key."),
                Err(e) => error.set_text(&e.to_string()),
            }
            glib::Propagation::Stop
        });
    }
    page.pack_start(&caption("Window shortcuts"), false, false, 12);
    let grid = gtk::Grid::new();
    grid.set_column_spacing(24);
    grid.set_row_spacing(4);
    for (row, (keys, action)) in [
        ("Ctrl+L", "Focus search"),
        ("Ctrl+,", "Options"),
        ("Ctrl+Q", "Quit"),
        ("F5", "Rescan"),
        ("Enter", "Open selected files"),
        ("Ctrl+C", "Copy selected paths"),
        ("Ctrl+A", "Select all results"),
    ]
    .into_iter()
    .enumerate()
    {
        grid.attach(&caption(keys), 0, row as i32, 1, 1);
        grid.attach(&caption(action), 1, row as i32, 1, 1);
    }
    page.pack_start(&grid, false, false, 0);
    page.pack_start(
        &caption("Use the tray menu or your global shortcut to bring the window back."),
        false,
        false,
        12,
    );
    page
}
fn appearance(draft: Rc<RefCell<Settings>>, autostart: Rc<Cell<bool>>) -> gtk::Box {
    let page = page();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let theme = gtk::ComboBoxText::new();
    for (name, label) in [
        ("system", "Follow desktop theme"),
        ("light", "Light"),
        ("dark", "Dark"),
    ] {
        theme.append(Some(name), label);
    }
    theme.set_active_id(Some(&draft.borrow().ui.theme));
    row.pack_start(&caption("Theme:"), false, false, 0);
    row.pack_start(&theme, false, false, 0);
    page.pack_start(&row, false, false, 0);
    {
        let d = draft.clone();
        theme.connect_changed(move |c| {
            if let Some(id) = c.active_id() {
                d.borrow_mut().ui.theme = id.to_string();
            }
        });
    }
    page.pack_start(&caption("Fonts, selection colours, buttons and dialogs use the native desktop toolkit. Animations and kinetic scrolling are disabled."),false,false,4);
    let login = gtk::CheckButton::with_label("Start File Minnow at login (in the tray)");
    login.set_active(autostart.get());
    login.set_tooltip_text(Some(
        "Adds File Minnow to your desktop's startup applications, so the global shortcut works right after login.",
    ));
    login.connect_toggled(move |b| autostart.set(b.is_active()));
    page.pack_start(&login, false, false, 0);
    for (label, field, value) in [
        ("Show a tray icon", 0, draft.borrow().ui.tray_enabled),
        (
            "Keep running in the tray when the window is closed",
            1,
            draft.borrow().ui.close_to_tray,
        ),
        (
            "Start hidden when a tray is available",
            2,
            draft.borrow().ui.start_hidden,
        ),
    ] {
        let toggle = gtk::CheckButton::with_label(label);
        toggle.set_active(value);
        let d = draft.clone();
        toggle.connect_toggled(move |b| match field {
            0 => d.borrow_mut().ui.tray_enabled = b.is_active(),
            1 => d.borrow_mut().ui.close_to_tray = b.is_active(),
            _ => d.borrow_mut().ui.start_hidden = b.is_active(),
        });
        page.pack_start(&toggle, false, false, 0);
    }
    page.pack_start(
        &caption("Without a tray host, the app stays visible and closing the window quits it."),
        false,
        false,
        4,
    );
    page.pack_start(&search_here(), false, false, 8);
    page
}
/// "Search Here with File Minnow" in the folder menus of the installed file
/// managers: added or removed at once, for this user only.
fn search_here() -> gtk::Box {
    use crate::integrations::{Locations, MANAGERS};
    let section = gtk::Box::new(gtk::Orientation::Vertical, 4);
    section.pack_start(
        &caption("“Search Here with File Minnow” in the folder menu of your file manager:"),
        false,
        false,
        0,
    );
    if crate::file_ops::confined() {
        section.pack_start(
            &caption("Not available in the snap package, which cannot change other applications' settings."),
            false,
            false,
            0,
        );
        return section;
    }
    let at = Rc::new(Locations::from_env());
    let grid = gtk::Grid::new();
    grid.set_row_spacing(4);
    grid.set_column_spacing(12);
    let mut rows = 0;
    let mut reload = false;
    for manager in MANAGERS {
        let state = manager.state(&at);
        if !state.available && !state.user {
            continue;
        }
        reload |= matches!(
            manager,
            crate::integrations::Manager::Thunar | crate::integrations::Manager::Dolphin
        );
        let name = gtk::Label::new(Some(manager.label()));
        name.set_xalign(0.);
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        let button = gtk::Button::new();
        let show = {
            let (status, button) = (status.clone(), button.clone());
            move |state: &crate::integrations::State| {
                if state.user {
                    status.set_text("Added for you");
                    button.set_label("Remove");
                    button.show();
                } else if state.system {
                    status.set_text("Added by the package");
                    button.hide();
                } else {
                    status.set_text("Not added");
                    button.set_label("Add");
                    button.show();
                }
            }
        };
        let at = at.clone();
        let refresh = show.clone();
        button.connect_clicked(move |button| {
            let state = manager.state(&at);
            let result = if state.user {
                manager.uninstall(&at)
            } else {
                manager.install(&at)
            };
            refresh(&manager.state(&at));
            if let Err(e) = result {
                let parent = button
                    .toplevel()
                    .and_then(|w| w.downcast::<gtk::Window>().ok());
                let dialog = gtk::MessageDialog::new(
                    parent.as_ref(),
                    gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
                    gtk::MessageType::Error,
                    gtk::ButtonsType::Close,
                    &format!("Cannot change {}: {e}", manager.label()),
                );
                dialog.connect_response(|d, _| crate::desktop::close(d));
                dialog.show();
            }
        });
        grid.attach(&name, 0, rows, 1, 1);
        grid.attach(&status, 1, rows, 1, 1);
        grid.attach(&button, 2, rows, 1, 1);
        button.set_no_show_all(true);
        show(&state);
        rows += 1;
    }
    if rows == 0 {
        section.pack_start(
            &caption("No supported file manager was found."),
            false,
            false,
            0,
        );
    } else {
        section.pack_start(&grid, false, false, 0);
    }
    if reload {
        section.pack_start(
            &caption("Thunar and Dolphin may need to be restarted to show the change."),
            false,
            false,
            0,
        );
    }
    section
}
