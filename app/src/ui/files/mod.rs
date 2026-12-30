//! The All Attachments page: files from every account, newest first. What
//! it says and how it cuts its rows is `mailrs_client::files`; this draws.

pub mod dialog;
pub mod thumbs;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use chrono::Local;
use gtk::{gdk, gio, glib, pango};
use mailrs_client::core::Core;
use mailrs_client::files::{self, Cursor, File, Filter, Kind, PAGE, Row, Section};
use mailrs_client::open_thread::pictures::THUMBNAIL_LIMIT;
use mailrs_domain::AccountId;
use mailrs_domain::translate::gettext;
use mailrs_store::files as store;

/// A tile's picture is this tall.
const PICTURE_HEIGHT: i32 = 104;

#[derive(Default)]
struct State {
    files: Vec<File>,
    rows: Vec<Row>,
    filter: Filter,
    count: i64,
    columns: usize,
    narrow: bool,
    /// The accounts whose mail is kept on this computer, where reading a
    /// picture costs no download.
    here: Vec<AccountId>,
    /// Those of them whose picture could not be made, not tried again.
    failed: HashSet<(AccountId, String, String)>,
}

impl State {
    /// Whether to make the picture of `file` from the copy kept here.
    fn makes_picture(&self, file: &File) -> bool {
        self.here.contains(&file.account_id)
            && file.size <= THUMBNAIL_LIMIT
            && !self.failed.contains(&key(file))
    }
}

/// Which file this is, whatever else about it changes.
fn key(file: &File) -> (AccountId, String, String) {
    (
        file.account_id,
        file.message_id.clone(),
        file.part_id.clone(),
    )
}

pub struct FilesPage {
    pub page: adw::ToolbarView,
    pub sidebar_button: gtk::ToggleButton,
    core: Rc<Core>,
    subtitle: gtk::Label,
    header: adw::HeaderBar,
    search: gtk::SearchEntry,
    /// Where the search field goes on a narrow page.
    search_row: gtk::Box,
    content: gtk::Stack,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListView,
    model: gio::ListStore,
    empty: gtk::Label,
    status: gtk::Box,
    status_label: gtk::Label,
    state: RefCell<State>,
    /// Counts the reads, so a late answer to an old one is dropped.
    reading: Cell<u64>,
    loading_more: Cell<bool>,
    refresh_queued: Cell<bool>,
    open: Box<dyn Fn(File)>,
}

/// A label that takes the width it gets and no more, ending in "…".
fn line(class: &str) -> gtk::Label {
    gtk::Label::builder()
        .css_classes([class])
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .width_chars(1)
        .max_width_chars(1)
        .build()
}

/// The drawn page a file with no picture shows: a few lines and its
/// extension.
pub fn sheet(name: &str, mime_type: &str) -> gtk::Box {
    let sheet = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(5)
        .css_classes(["files-sheet"])
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    for at in 0..4 {
        let bar = gtk::Box::builder().css_classes(["files-bar"]).build();
        if at == 2 {
            bar.set_margin_end(14);
        }
        sheet.append(&bar);
    }
    let extension = files::extension(name).to_uppercase();
    if !extension.is_empty() {
        let badge = gtk::Label::builder()
            .label(extension.chars().take(4).collect::<String>())
            .css_classes(["files-badge"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .vexpand(true)
            .build();
        match Kind::of(mime_type, name) {
            Kind::Pdfs => badge.add_css_class("pdf"),
            Kind::Documents => badge.add_css_class("doc"),
            Kind::Pictures | Kind::Other => {}
        }
        sheet.append(&badge);
    }
    sheet
}

impl FilesPage {
    pub fn new(core: Rc<Core>, open: Box<dyn Fn(File)>) -> Rc<FilesPage> {
        let sidebar_button = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text(gettext("Show Mailboxes"))
            .visible(false)
            .build();
        let subtitle = gtk::Label::builder()
            .css_classes(["files-count"])
            .xalign(0.0)
            .build();
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .css_classes(["files-title"])
            .build();
        titles.append(
            &gtk::Label::builder()
                .label(gettext("Attachments"))
                .css_classes(["files-heading-title"])
                .xalign(0.0)
                .accessible_role(gtk::AccessibleRole::Heading)
                .build(),
        );
        titles.append(&subtitle);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Name or sender"))
            .width_request(230)
            .css_classes(["files-search"])
            .valign(gtk::Align::Center)
            .build();
        crate::ui::name(&search, &gettext("Search attachments"));
        let header = adw::HeaderBar::builder().show_title(false).build();
        header.pack_start(&sidebar_button);
        header.pack_start(&titles);
        header.pack_end(&search);
        let search_row = gtk::Box::builder()
            .css_classes(["files-search-row"])
            .visible(false)
            .build();

        let chips = adw::WrapBox::builder()
            .child_spacing(8)
            .line_spacing(8)
            .css_classes(["files-chips"])
            .accessible_role(gtk::AccessibleRole::Group)
            .build();
        crate::ui::name(&chips, &gettext("Kind of file"));

        let model = gio::ListStore::new::<glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        let list = gtk::ListView::builder()
            .model(&gtk::NoSelection::new(Some(model.clone())))
            .factory(&factory)
            .tab_behavior(gtk::ListTabBehavior::Item)
            .css_classes(["files-list"])
            .build();
        // External, so the rows never hold the page wider than the window.
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vexpand(true)
            .child(&list)
            .build();
        let empty = gtk::Label::builder()
            .css_classes(["files-empty"])
            .valign(gtk::Align::Start)
            .wrap(true)
            .build();
        let content = gtk::Stack::new();
        content.add_named(&scroller, Some("files"));
        content.add_named(&empty, Some("empty"));

        let spinner = gtk::Spinner::builder().spinning(true).build();
        let status_label = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .build();
        let status = gtk::Box::builder()
            .spacing(10)
            .css_classes(["files-status"])
            .visible(false)
            .build();
        status.append(&spinner);
        status.append(&status_label);

        let page = adw::ToolbarView::builder()
            .css_classes(["files-page"])
            .content(&content)
            .build();
        page.add_top_bar(&header);
        page.add_top_bar(&search_row);
        page.add_top_bar(&chips);
        page.add_bottom_bar(&status);

        let this = Rc::new(FilesPage {
            page,
            sidebar_button,
            core,
            subtitle,
            header,
            search,
            search_row,
            content,
            scroller,
            list,
            model,
            empty,
            status,
            status_label,
            state: RefCell::new(State {
                columns: 1,
                ..State::default()
            }),
            reading: Cell::new(0),
            loading_more: Cell::new(false),
            refresh_queued: Cell::new(false),
            open,
        });
        this.add_chips(&chips);
        this.connect(&factory);
        this
    }

    fn add_chips(self: &Rc<Self>, chips: &adw::WrapBox) {
        let kinds = std::iter::once(None).chain(Kind::ALL.into_iter().map(Some));
        let mut first: Option<gtk::ToggleButton> = None;
        for kind in kinds {
            let content = gtk::Box::builder().spacing(7).build();
            let icon = kind.map(|kind| match kind {
                Kind::Pictures => "image-x-generic-symbolic",
                Kind::Pdfs => "x-office-document-symbolic",
                Kind::Documents => "text-x-generic-symbolic",
                Kind::Other => "folder-symbolic",
            });
            if let Some(icon) = icon {
                content.append(&gtk::Image::from_icon_name(icon));
            }
            content.append(&gtk::Label::new(Some(&files::chip_words(kind))));
            let chip = gtk::ToggleButton::builder()
                .child(&content)
                .css_classes(["files-chip"])
                .active(kind.is_none())
                .build();
            crate::ui::name(&chip, &files::chip_words(kind));
            match &first {
                Some(first) => chip.set_group(Some(first)),
                None => first = Some(chip.clone()),
            }
            let weak = Rc::downgrade(self);
            chip.connect_toggled(move |chip| {
                if chip.is_active()
                    && let Some(this) = weak.upgrade()
                {
                    this.state.borrow_mut().filter.kind = kind;
                    this.show_from_the_top();
                }
            });
            chips.append(&chip);
        }
    }

    fn connect(self: &Rc<Self>, factory: &gtk::SignalListItemFactory) {
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |search| {
            if let Some(this) = weak.upgrade() {
                this.state.borrow_mut().filter.words = search.text().into();
                this.show_from_the_top();
            }
        });
        factory.connect_setup(|_, item| {
            let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            item.set_activatable(false);
            item.set_selectable(false);
            item.set_focusable(false);
            item.set_child(Some(
                &gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .css_classes(["files-row"])
                    .build(),
            ));
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            let (Some(this), Some(item)) = (weak.upgrade(), item.downcast_ref::<gtk::ListItem>())
            else {
                return;
            };
            let (Some(child), Some(row)) = (
                item.child().and_downcast::<gtk::Box>(),
                item.item().and_downcast::<glib::BoxedAnyObject>(),
            ) else {
                return;
            };
            this.fill_row(&child, &row.borrow::<Row>(), item.position() == 0);
        });
        factory.connect_unbind(|_, item| {
            let child = item
                .downcast_ref::<gtk::ListItem>()
                .and_then(|item| item.child())
                .and_downcast::<gtk::Box>();
            while let Some(tile) = child.as_ref().and_then(|child| child.first_child()) {
                if let Some(child) = &child {
                    child.remove(&tile);
                }
            }
        });
        // The viewport's width is known only once it is allocated, when
        // nothing may be added or removed, so the rows are cut after it.
        let weak = Rc::downgrade(self);
        self.scroller.hadjustment().connect_page_size_notify(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.fit();
                }
            });
        });
        let weak = Rc::downgrade(self);
        self.scroller.vadjustment().connect_value_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.load_near_the_end();
            }
        });
        // A window tall enough to show all that is held never scrolls.
        let weak = Rc::downgrade(self);
        self.scroller.vadjustment().connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.load_near_the_end();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| match weak.upgrade() {
            Some(this) if this.arrow(key) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        self.list.add_controller(keys);
    }

    /// Cuts the rows again when the page's width changed what fits.
    fn fit(self: &Rc<Self>) {
        let width = self.scroller.hadjustment().page_size() as i32;
        if width <= 0 {
            return;
        }
        let narrow = width <= files::NARROW;
        let columns = files::columns(width - if narrow { 24 } else { 36 }, narrow);
        let (was_narrow, was_columns) = {
            let state = self.state.borrow();
            (state.narrow, state.columns)
        };
        if narrow != was_narrow {
            self.state.borrow_mut().narrow = narrow;
            if narrow {
                self.header.remove(&self.search);
                self.search.set_hexpand(true);
                self.search.set_width_request(-1);
                self.search_row.append(&self.search);
                self.page.add_css_class("narrow");
            } else {
                self.search_row.remove(&self.search);
                self.search.set_hexpand(false);
                self.search.set_width_request(230);
                self.header.pack_end(&self.search);
                self.page.remove_css_class("narrow");
            }
            self.search_row.set_visible(narrow);
        }
        if columns != was_columns {
            self.state.borrow_mut().columns = columns;
            self.cut_rows(0);
        }
    }

    /// How many files are held, and how many there are.
    #[cfg(test)]
    pub(in crate::ui) fn counts(&self) -> (usize, i64) {
        let state = self.state.borrow();
        (state.files.len(), state.count)
    }

    #[cfg(test)]
    pub(in crate::ui) fn first_is(&self, message_id: &str) -> bool {
        let state = self.state.borrow();
        state.files.first().is_some_and(|f| f.message_id == message_id)
    }

    #[cfg(test)]
    pub(in crate::ui) fn tile_shown(&self, at: usize) -> bool {
        named(self.list.upcast_ref(), &format!("tile-{at}")).is_some_and(|tile| tile.is_mapped())
    }

    #[cfg(test)]
    pub(in crate::ui) fn scroll_to_end(&self) -> bool {
        let at = self.scroller.vadjustment();
        at.set_value(at.upper());
        at.value() > 2.0 * at.page_size()
    }

    pub fn focus_search(&self) {
        self.search.grab_focus();
    }

    /// Reads again what the page holds, after mail changed under it. Bursts
    /// of changes make one read.
    pub fn refresh(self: &Rc<Self>) {
        if self.refresh_queued.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(this) = weak.upgrade() {
                this.refresh_queued.set(false);
                // Left since it was asked for: the next visit reads afresh.
                if !this.page.is_mapped() {
                    return;
                }
                let held = this.state.borrow().files.len();
                this.read(held.max(PAGE), false);
            }
        });
    }

    /// Lets go of the list and its tiles once the page is left, so a long
    /// look through it does not stay in memory. The filter stays.
    pub fn forget(&self) {
        // A read still on its way is dropped.
        self.reading.set(self.reading.get() + 1);
        {
            let mut state = self.state.borrow_mut();
            state.files = Vec::new();
            state.rows = Vec::new();
            state.count = 0;
        }
        self.model.remove_all();
        self.scroller.vadjustment().set_value(0.0);
    }

    /// Reads the page's files. `here` are the accounts whose mail is kept
    /// on this computer.
    pub fn show(self: &Rc<Self>, here: Vec<AccountId>) {
        self.state.borrow_mut().here = here;
        let held = self.state.borrow().files.len();
        self.read(held.max(PAGE), false);
    }

    fn show_from_the_top(self: &Rc<Self>) {
        self.read(PAGE, true);
    }

    fn read(self: &Rc<Self>, limit: usize, from_the_top: bool) {
        let reading = self.reading.get() + 1;
        self.reading.set(reading);
        let filter = self.state.borrow().filter.clone();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let asked = filter.clone();
            let found = this
                .core
                .read(move |c| {
                    Ok((
                        store::list(c, &asked, None, limit)?,
                        store::count(c, &asked)?,
                        store::progress(c)?,
                    ))
                })
                .await;
            if this.reading.get() != reading {
                return;
            }
            match found {
                Ok((found, count, progress)) => {
                    this.take(found, count, &filter);
                    let status = files::status_words(progress);
                    this.status.set_visible(status.is_some());
                    this.status_label.set_label(&status.unwrap_or_default());
                    if from_the_top {
                        this.scroller.vadjustment().set_value(0.0);
                    }
                }
                Err(err) => tracing::warn!(%err, "could not read the attachments"),
            }
        });
    }

    fn take(self: &Rc<Self>, found: Vec<File>, count: i64, filter: &Filter) {
        let focused = self
            .focused_tile()
            .and_then(|at| self.state.borrow().files.get(at).map(key));
        let changed_from = {
            let mut state = self.state.borrow_mut();
            let same = state
                .files
                .iter()
                .zip(&found)
                .take_while(|(old, new)| old == new)
                .count();
            let changed = same < state.files.len() || same < found.len();
            state.files = found;
            state.count = count;
            changed.then_some(same)
        };
        self.subtitle.set_label(&files::count_words(count));
        let none = self.state.borrow().files.is_empty();
        self.empty.set_label(&files::empty_words(filter));
        self.content
            .set_visible_child_name(if none { "empty" } else { "files" });
        if let Some(from) = changed_from {
            self.cut_rows(from);
            // The rows swapped in are new widgets, so the focus goes back
            // to the file that had it, and the page stays where it was.
            let now_at = focused.and_then(|focused| {
                let files = &self.state.borrow().files;
                files.iter().position(|file| key(file) == focused)
            });
            if let Some(at) = now_at {
                self.focus_tile(at, true);
            }
        }
        self.load_near_the_end_later();
    }

    fn load_near_the_end(self: &Rc<Self>) {
        let at = self.scroller.vadjustment();
        if self.scroller.is_mapped()
            && at.page_size() > 0.0
            && at.value() + 2.0 * at.page_size() >= at.upper()
        {
            self.load_more();
        }
    }

    /// The same check once the rows just swapped in are laid out, for the
    /// times the adjustment has nothing new to say.
    fn load_near_the_end_later(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(100), move || {
            if let Some(this) = weak.upgrade() {
                this.load_near_the_end();
            }
        });
    }

    fn load_more(self: &Rc<Self>) {
        let (after, filter, held) = {
            let state = self.state.borrow();
            let held = state.files.len();
            if held as i64 >= state.count {
                return;
            }
            let after = state.files.last().map(Cursor::from);
            (after, state.filter.clone(), held)
        };
        if self.loading_more.replace(true) {
            return;
        }
        let reading = self.reading.get();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let found = this
                .core
                .read(move |c| store::list(c, &filter, after.as_ref(), PAGE))
                .await;
            this.loading_more.set(false);
            match found {
                Ok(found) if this.reading.get() == reading => {
                    this.state.borrow_mut().files.extend(found);
                    this.cut_rows(held);
                }
                // What it asked after has changed; ask again.
                Ok(_) => this.load_near_the_end_later(),
                Err(err) => tracing::warn!(%err, "could not read more attachments"),
            }
        });
    }

    /// Cuts the files into rows and swaps in the ones from the first that
    /// holds file `changed_from` or differs, so the rows above stay put.
    fn cut_rows(&self, changed_from: usize) {
        let (first, old, new) = {
            let mut state = self.state.borrow_mut();
            let (now, starts) = (
                Local::now(),
                mailrs_client::locale_time::week_start_weekday(),
            );
            let sections: Vec<Section> = state
                .files
                .iter()
                .map(|file| files::section(file.date, now, starts))
                .collect();
            let rows = files::rows(&sections, state.columns);
            let first = state
                .rows
                .iter()
                .zip(&rows)
                .take_while(|(old, new)| old == new && new.files.end <= changed_from)
                .count();
            let old = state.rows.len() - first;
            state.rows = rows;
            let new: Vec<glib::BoxedAnyObject> = state.rows[first..]
                .iter()
                .cloned()
                .map(glib::BoxedAnyObject::new)
                .collect();
            (first, old, new)
        };
        // Binding reads the state, so the borrow ends before this.
        self.model.splice(first as u32, old as u32, &new);
    }

    fn fill_row(self: &Rc<Self>, child: &gtk::Box, row: &Row, top: bool) {
        while let Some(old) = child.first_child() {
            child.remove(&old);
        }
        let (files, columns) = {
            let state = self.state.borrow();
            let Some(files) = state.files.get(row.files.clone()) else {
                return;
            };
            (files.to_vec(), state.columns)
        };
        if let Some(section) = row.heading {
            let heading = gtk::Label::builder()
                .label(files::section_title(section, Local::now()))
                .css_classes(["files-section"])
                .xalign(0.0)
                .accessible_role(gtk::AccessibleRole::Heading)
                .build();
            if top {
                heading.add_css_class("top");
            }
            child.append(&heading);
        }
        let tiles = gtk::Box::builder()
            .spacing(files::TILE_GAP)
            .homogeneous(true)
            .build();
        let drawn = files.len();
        for (at, file) in files.into_iter().enumerate() {
            tiles.append(&self.tile(file, row.files.start + at));
        }
        for _ in drawn..columns {
            tiles.append(&gtk::Box::builder().build());
        }
        child.append(&tiles);
    }

    pub(in crate::ui) fn tile(self: &Rc<Self>, file: File, index: usize) -> gtk::Button {
        let now = Local::now();
        // The picture lies over an empty box, so its own size never counts.
        let holder = gtk::Overlay::builder()
            .css_classes(["files-pic"])
            .overflow(gtk::Overflow::Hidden)
            .build();
        holder.set_child(Some(
            &gtk::Box::builder()
                .height_request(PICTURE_HEIGHT)
                .hexpand(true)
                .build(),
        ));
        let drawn = sheet(&file.filename, &file.mime_type);
        holder.add_overlay(&drawn);
        if Kind::of(&file.mime_type, &file.filename) == Kind::Pictures {
            self.picture(&holder, drawn.upcast(), &file);
        }
        let name = line("files-name");
        name.set_label(&file.filename);
        let sender = line("files-sub");
        sender.set_label(&files::sender(&file));
        let details = line("files-sub");
        details.set_label(&files::tile_details(&file, now));
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&holder);
        body.append(&name);
        body.append(&sender);
        body.append(&details);
        let tile = gtk::Button::builder()
            .child(&body)
            .css_classes(["files-tile"])
            .tooltip_text(&file.filename)
            .build();
        tile.set_widget_name(&format!("tile-{index}"));
        crate::ui::name(&tile, &files::tile_name(&file, now));
        let weak = Rc::downgrade(self);
        tile.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                (this.open)(file.clone());
            }
        });
        tile
    }

    /// Puts the file's small picture over its sheet while the tile is on
    /// screen, and lets it go with the tile off screen.
    fn picture(self: &Rc<Self>, holder: &gtk::Overlay, sheet: gtk::Widget, file: &File) {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .build();
        holder.add_overlay(&picture);
        let (weak, file) = (Rc::downgrade(self), file.clone());
        picture.connect_map(move |picture| {
            if let Some(this) = weak.upgrade() {
                this.load(picture.clone(), sheet.clone(), file.clone());
            }
        });
        picture.connect_unmap(|picture| picture.set_paintable(None::<&gdk::Paintable>));
    }

    pub(in crate::ui) fn load(self: &Rc<Self>, picture: gtk::Picture, sheet: gtk::Widget, file: File) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            // One that arrives after its tile left the screen is dropped.
            if let Some(texture) = this.texture(&file).await
                && picture.is_mapped()
            {
                picture.set_paintable(Some(&texture));
                sheet.set_visible(false);
            }
        });
    }

    /// The stored picture of `file`. An account whose mail is kept here
    /// makes it from its own copy the first time; no other file is read.
    pub async fn texture(self: &Rc<Self>, file: &File) -> Option<gdk::Texture> {
        let (account_id, message_id, part_id) = (
            file.account_id,
            file.message_id.clone(),
            file.part_id.clone(),
        );
        let read = move |c: &rusqlite::Connection| store::thumb(c, account_id, &message_id, &part_id);
        let mut thumb = self.core.read(read.clone()).await.ok()?;
        if thumb.is_none() && self.state.borrow().makes_picture(file) {
            let sync = self.core.account(file.account_id)?;
            let (message_id, attachment_id) =
                (file.message_id.clone(), file.attachment_id.clone());
            let data = self
                .core
                .call_for(file.account_id, async move {
                    sync.attachment(&message_id, &attachment_id).await
                })
                .await
                .ok();
            if let Some(data) = data {
                thumbs::keep(
                    &self.core,
                    file.account_id,
                    file.message_id.clone(),
                    file.attachment_id.clone(),
                    data,
                )
                .await;
                thumb = self.core.read(read).await.ok()?;
            }
            if thumb.is_none() {
                self.state.borrow_mut().failed.insert(key(file));
            }
        }
        crate::ui::texture::decode_off_thread(glib::Bytes::from_owned(thumb?)).await
    }

    /// Loads the picture of a tile on screen, after the dialog stored one.
    pub fn redraw(self: &Rc<Self>, file: &File) {
        let at = self.state.borrow().files.iter().position(|f| f == file);
        let picture = at
            .and_then(|at| named(self.list.upcast_ref(), &format!("tile-{at}")))
            .and_downcast::<gtk::Button>()
            .and_then(|tile| tile.child()?.first_child()?.last_child())
            .and_downcast::<gtk::Picture>();
        if let Some(picture) = picture
            && let Some(sheet) = picture.prev_sibling()
        {
            self.load(picture, sheet, file.clone());
        }
    }

    /// Moves the focus from the tile that has it: one along with Left and
    /// Right, one row with Up and Down. `false` for any other key, or with
    /// the focus somewhere else.
    fn arrow(&self, key: gdk::Key) -> bool {
        let Some(at) = self.focused_tile() else {
            return false;
        };
        let target = {
            let state = self.state.borrow();
            let Some(row) = state.rows.iter().position(|r| r.files.contains(&at)) else {
                return false;
            };
            let column = at - state.rows[row].files.start;
            let down = |to: usize| {
                state
                    .rows
                    .get(to)
                    .map(|r| r.files.start + column.min(r.files.len() - 1))
            };
            match key {
                gdk::Key::Left => at.checked_sub(1),
                gdk::Key::Right => Some(at + 1).filter(|to| *to < state.files.len()),
                gdk::Key::Up => row.checked_sub(1).and_then(down),
                gdk::Key::Down => down(row + 1),
                _ => return false,
            }
        };
        if let Some(target) = target {
            self.focus_tile(target, false);
        }
        true
    }

    /// The file whose tile has the focus.
    fn focused_tile(&self) -> Option<usize> {
        let tile = self.list.root()?.focus()?;
        tile.widget_name().strip_prefix("tile-")?.parse().ok()
    }

    /// Focuses the tile of file `at`, bringing it into view unless `stay`
    /// keeps the page where it is.
    pub(in crate::ui) fn focus_tile(&self, at: usize, stay: bool) {
        let row = self
            .state
            .borrow()
            .rows
            .iter()
            .position(|r| r.files.contains(&at));
        let Some(row) = row else { return };
        let scrolled = self.scroller.vadjustment();
        let kept = stay.then(|| scrolled.value());
        self.list
            .scroll_to(row as u32, gtk::ListScrollFlags::NONE, None);
        let list = self.list.clone();
        glib::idle_add_local_once(move || {
            if let Some(tile) = named(list.upcast_ref(), &format!("tile-{at}")) {
                tile.grab_focus();
            }
            if let Some(value) = kept {
                scrolled.set_value(value);
            }
        });
    }
}

/// The widget called `name` under `root`.
fn named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    std::iter::successors(root.first_child(), |child| child.next_sibling())
        .find_map(|child| named(&child, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_made_here_once_and_only_of_a_small_enough_file() {
        let mut file = File {
            account_id: 1,
            message_id: "m".into(),
            thread_id: "t".into(),
            part_id: "1".into(),
            filename: "a.jpg".into(),
            mime_type: "image/jpeg".into(),
            size: THUMBNAIL_LIMIT,
            attachment_id: "a".into(),
            date: 0,
            from_name: None,
            from_addr: None,
            subject: String::new(),
            has_thumb: false,
        };
        let mut state = State::default();
        assert!(!state.makes_picture(&file), "the account's mail is elsewhere");
        state.here.push(1);
        assert!(state.makes_picture(&file));
        state.failed.insert(key(&file));
        assert!(!state.makes_picture(&file), "it failed already");
        state.failed.clear();
        file.size += 1;
        assert!(!state.makes_picture(&file));
    }
}
