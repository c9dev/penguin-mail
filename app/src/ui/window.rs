//! The main window: sidebar, thread list, and conversation, plus the
//! first-run pages. It reacts to engine events and turns user actions into
//! calls on the sync core.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::listing::places::Folders;
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_domain::{
    Account, AccountId, AccountState, Category, ChangeEvent, EpochMillis, Label, Provider,
    RemoveSetting, Role, Target, ThreadSummary,
};
use mailrs_sync::sign_in::{Browser, Wanted};
use mailrs_sync::{
    Emptiable, History, MailAction, MovedFrom, Offers, Permitted, Scope, TriageAction, View,
    Withheld,
};

use super::add_account::{Done, Opening, OwnStart};
use super::calendar::{CalendarView, Hooks};
use super::confirm::{Answer, Tone, confirm};
use super::contact_card;
use super::conversation::{Action, ConversationView};
use super::notices;
use super::permission;
use super::sidebar::Sidebar;
use super::thread_list::{Picked, ThreadList};
use super::{Mailbox, welcome};
use crate::app::{App, Signature};
use futures::FutureExt;
use futures::future::{LocalBoxFuture, Shared};
use mailrs_client::add_account::browser::{self, Again};
use mailrs_client::assistant::ToolRequest;
use mailrs_client::compose::{self, ReplyKind};
use mailrs_client::core::Core;
use mailrs_client::drafts::editing::{self, Ask};
use mailrs_client::import::job::Job;
use mailrs_client::listing::ListingRun;
use mailrs_client::listing::on_screen::{self, OnScreen, Redraw, Reveal};
use mailrs_client::offered::Filing;
use mailrs_client::open_thread::{BodyState, OpenThread};
use mailrs_client::permission::{Occasion, Permission};
use mailrs_client::press::aftermath::{Cause, covers, keeps_imported, leaves, some_stayed};
use mailrs_client::press::reach::Reach;
use mailrs_client::press::triage;
use mailrs_client::press::{self, Press, PressEffects, Pressed, Question};
use mailrs_client::settings::{Change, Effect, Settings, Space};
use mailrs_client::tasks::from_mail::FromMail;
use mailrs_client::unread::Counted;

mod above;
mod across;
mod aftermath;
mod arrange;
mod assistant;
mod attachments;
mod cards;
mod categories;
#[cfg(test)]
pub(crate) mod checks;
mod column_width;
mod customize_mailboxes;
#[cfg(test)]
pub(crate) use customize_mailboxes::check_released;
mod attention;
mod detached;
mod export;
mod files;
mod flags;
mod followup;
mod gates;
mod hide_my_email;
mod images;
mod in_flight;
mod invitation;
mod link_menu;
mod loose;
mod message_actions;
mod message_menu;
mod notice;
mod organize;
mod outbox;
mod pgp;
mod pictures;
pub(super) mod previews;
pub(crate) use previews::folder as previews_folder;
mod reach;
mod read_folder;
mod reminders;
mod reveal;
mod room;
mod row_buttons;
mod rule_from;
mod save_contacts;
mod scheduled;
mod searching;
mod senders;
pub(crate) mod shortcuts;
mod smart_trash;
mod spaces;
mod storage;
mod thread;
mod translation;
mod trash;
mod undo_send;

pub use notice::Notice;

/// Whether a refresh should list the mailbox again. Listing a folder or a
/// search means a Gmail search for every account on screen, so the window
/// asks for one only when the rows themselves can have changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reload {
    Yes,
    No,
}

type AccountAction = Box<dyn Fn(&Rc<MainWindow>, Account)>;

pub struct MainWindow {
    pub window: adw::Window,
    actions: gio::SimpleActionGroup,
    app: Weak<App>,
    core: Rc<Core>,
    toasts: adw::ToastOverlay,
    /// Mail actions still on their way to the server: the rows they took
    /// out of the list and the toast that speaks for them.
    in_flight: in_flight::InFlight,
    toast_on_screen: in_flight::ToastOnScreen,
    /// Every notice that is up: what the bell, its popover and the urgent
    /// cards over the list show.
    notices: RefCell<notices::Items>,
    /// Counts the Online Accounts notice's refreshes, so an older one that
    /// ends late does not show a stale notice.
    goa_banner_reads: Cell<u64>,
    /// When the first key of a two-key sequence such as G then I came.
    sequence: Cell<Option<std::time::Instant>>,
    /// The main menu's update entry: Check for Updates, or what to do with
    /// the one that is waiting.
    update_menu: gio::Menu,
    /// The About window while it is open, so an update's progress reaches
    /// its button.
    about: RefCell<Option<Rc<crate::ui::about::About>>>,
    /// The Contacts space.
    pub contacts: Rc<super::contacts::Contacts>,
    pub tasks: Rc<super::tasks::Tasks>,
    /// Preferences while it is open, so another press brings it back
    /// rather than stacking a second one.
    preferences: RefCell<Option<Rc<super::preferences::dialog::Dialog>>>,
    /// Import Mail is up, so the end of an import needs no toast.
    import_open: Cell<bool>,
    /// The keyring notice while there is no account, and so no bell.
    keyring_banner: adw::Banner,
    stack: gtk::Stack,
    split: adw::OverlaySplitView,
    /// The mail's list and conversation, or the calendar, beside the
    /// sidebar: inside `split`, so the sidebar and its Mail / Calendar
    /// switch stay on screen with either.
    spaces: gtk::Stack,
    nav: adw::NavigationSplitView,
    /// The All Attachments page, in the mail space's place.
    files: Rc<super::files::FilesPage>,
    /// The same two pages with the list above the message.
    above: Rc<above::Above>,
    pub calendar: Rc<CalendarView>,
    /// Whether the accounts have been read once, when the window goes
    /// back to the space it showed last.
    space_restored: Cell<bool>,
    startup_account_applied: Cell<bool>,
    sidebar: Rc<Sidebar>,
    list: Rc<ThreadList>,
    conversation: Rc<ConversationView>,
    /// The mailbox on screen and everything that lists it: the feed, the
    /// search field's typing and the server search still out.
    listing: Rc<ListingRun>,
    /// The accounts read in flight, which a redraw of the row colours
    /// waits for, since the colours come with it.
    accounts_read: RefCell<Option<Shared<LocalBoxFuture<'static, ()>>>>,
    authorizing: Cell<bool>,
    /// The address the browser sign-in under way opened, so another press
    /// of Sign In opens it again after the tab was closed.
    sign_in_url: RefCell<Option<String>>,
    /// A reply or forward is waiting for its message's body to arrive, so
    /// pressing the button again does not open a second composer.
    answer_waits: Cell<bool>,
    emptying: Cell<bool>,
    /// The folders being marked read, by account and folder, so a second
    /// click on one waits for the first run.
    reading: RefCell<HashSet<(Option<AccountId>, String)>>,
    assistant: Rc<super::assistant::AssistantPane>,
    assistant_split: adw::OverlaySplitView,
    assistant_window: RefCell<Option<adw::Window>>,
    /// The group must outlive construction to keep the adjoining toolbars aligned.
    toolbar_heights: gtk::SizeGroup,
    assistant_top_bar: Option<gtk::Widget>,
    categories: categories::CategoryBar,
    /// Focused and Other, over one Microsoft account's inbox.
    focus: categories::CategoryBar,
    follow_up: followup::FollowUpBanner,
    /// The inline images and the attachment rows' pictures already
    /// fetched.
    pictures: Rc<pictures::Pictures>,
    /// Senders whose remote images may load. Read from the store once and
    /// kept here, since every thread that opens asks about it.
    image_senders: RefCell<Vec<mailrs_store::image_senders::ImageSender>>,
    /// The conversations in windows of their own, each with the mailbox it
    /// was opened from and its own action group, so a flag colour, an
    /// undo or a gate set again reaches them too. An entry that no longer
    /// upgrades is a window somebody closed.
    detached: RefCell<Vec<detached::Detached>>,
    /// The scratch copies of attachments this window opened.
    previews: previews::Previews,
    /// Undo Send: the sends waiting out their delay, and what calls each
    /// one back.
    undo_sends: RefCell<scheduled::UndoSends>,
    /// The event the next-event card shows, so a click on it knows where
    /// to open the calendar. `None` while the card is hidden.
    next_up: RefCell<Option<crate::ui::calendar::next::NextUp>>,
    /// The label picker about to open is Gmail's Move to: a pick moves.
    moving_pick: Cell<bool>,
    /// The next-event card's reads; only the newest writes the card.
    next_card: Rc<crate::ui::calendar::run::NextCard>,
}

/// The class that marks a toplevel window dark. `@media
/// (prefers-color-scheme: dark)` never matches this app's own
/// stylesheet on GTK 4.22 (the gtk4-css-support skill confirms it), so
/// every dark rule in `app/data/style.css` and `calendar::tint` keys off
/// this class instead of that query.
pub(super) const DARK_CLASS: &str = "app-dark";
/// Marks a window that takes the mockup's window, sidebar and view
/// colours in place of libadwaita's (style.css).
const SURFACES_CLASS: &str = "app-surfaces";
/// Marks a window while the desktop accent is orange, so style.css can
/// give filled controls the darker orange that holds white text at AA.
const ACCENT_ORANGE_CLASS: &str = "accent-orange";

/// Puts [`DARK_CLASS`] on `window` while libadwaita is dark, and keeps it
/// current for as long as the window lives. Every toplevel `adw::Window`
/// this app opens calls this once, right after building it, so the
/// mockup's window, sidebar and view colours reach it: the main window
/// and each detached conversation (`window/detached.rs`), the composer
/// (`composer/mod.rs`), the attachment preview
/// (`window/attachments.rs`), the message-source viewer
/// (`window/detached.rs`), and the startup-failure window (`main.rs`).
/// An `adw::Dialog` such as Preferences or an alert needs no separate
/// call: it is presented inside its parent window's own tree, so it
/// inherits these colours through the CSS custom properties already set
/// there.
pub(crate) fn track_dark_class(window: &adw::Window) {
    // The macOS menu follows the application's active window, including
    // composers and separate conversations, rather than a floating window.
    #[cfg(target_os = "macos")]
    window.set_application(
        gio::Application::default()
            .and_downcast::<gtk::Application>()
            .as_ref(),
    );
    window.add_css_class(SURFACES_CLASS);
    let style = adw::StyleManager::default();
    let target = window.downgrade();
    let mark = move |style: &adw::StyleManager| {
        let Some(window) = target.upgrade() else {
            return;
        };
        match style.is_dark() {
            true => window.add_css_class(DARK_CLASS),
            false => window.remove_css_class(DARK_CLASS),
        }
    };
    mark(&style);
    let target = window.downgrade();
    let mark_accent = move |style: &adw::StyleManager| {
        let Some(window) = target.upgrade() else {
            return;
        };
        match style.accent_color() == adw::AccentColor::Orange {
            true => window.add_css_class(ACCENT_ORANGE_CLASS),
            false => window.remove_css_class(ACCENT_ORANGE_CLASS),
        }
    };
    mark_accent(&style);
    // The style manager lives as long as the process; the handlers go
    // with the window they mark.
    let handlers = RefCell::new(vec![
        style.connect_dark_notify(mark),
        style.connect_accent_color_notify(mark_accent),
    ]);
    window.connect_destroy(move |_| {
        for handler in handlers.take() {
            adw::StyleManager::default().disconnect(handler);
        }
    });
}

use mailrs_client::filing::picker::{Mark, filing_choice, label_row_name, move_choice, shown_name};

/// The mark of a row that is on the mail, or not.
fn mark(applied: bool) -> Mark {
    match applied {
        true => Mark::On,
        false => Mark::Off,
    }
}

use mailrs_client::press::words::{
    deleted_forever as deleted_forever_message, vip_changed as vip_message,
};

/// What a mailbox that would not load says.
fn load_failed(err: &impl std::fmt::Display) -> String {
    with_reason(&gettext("Could not load mail: {reason}"), err, &[])
}

/// What the window says once `browser`'s sign-in comes back. Google's
/// consent adds the account or finds the one already here, and says
/// "Added" either way; Microsoft's runs from here only for an account
/// already added.
fn signed_in_toast(browser: Browser, account: &Account) -> String {
    match browser {
        Browser::Google => fill(
            &gettext("Added {account}. Downloading mail…"),
            &[("account", &account.email)],
        ),
        Browser::Microsoft => fill(
            &gettext("{account} is signed in again."),
            &[("account", &account.email)],
        ),
    }
}

/// Where release builds, which carry the Google client, are published.
const RELEASES: &str = "https://github.com/c9dev/penguin-mail/releases";

/// Says a print did not go through.
pub(crate) fn print_failed(reason: &str) -> String {
    with_reason(&gettext("Could not print: {reason}"), &reason, &[])
}

/// A toast's title as Pango markup. A toast reads its title as markup, so
/// a label called "R&D" would otherwise show nothing at all.
pub(crate) fn toast_title(text: &str) -> glib::GString {
    glib::markup_escape_text(text)
}

/// The first monitor's size in logical pixels, which a remembered window
/// is cut down to. No display or monitor leaves it unbounded.
fn monitor_size() -> (i32, i32) {
    gtk::gdk::Display::default()
        .and_then(|display| display.monitors().item(0))
        .and_then(|monitor| monitor.downcast::<gtk::gdk::Monitor>().ok())
        .map_or((i32::MAX, i32::MAX), |monitor| {
            let area = monitor.geometry();
            (area.width(), area.height())
        })
}

impl MainWindow {
    /// A drag may use spare room, but must not fold away its own divider.
    fn fit_column_width(&self, column: mailrs_client::settings::MailColumn, width: i32) -> i32 {
        let (reading, reading_buttons) = self.conversation.least_width();
        let (calendar, calendar_buttons) = self.calendar.least_width();
        let controls =
            if self.assistant_split.shows_sidebar() && !self.assistant_split.is_collapsed() {
                0
            } else {
                reading_buttons.max(calendar_buttons)
            };
        let available = match column {
            mailrs_client::settings::MailColumn::Mailboxes => {
                let list = self
                    .list
                    .page
                    .measure(gtk::Orientation::Horizontal, -1)
                    .0
                    .max(match self.above.stacked() {
                        true => 0,
                        false => self.nav.min_sidebar_width() as i32,
                    });
                let mail = match self.above.stacked() {
                    true => list.max(reading),
                    false => list + reading,
                };
                self.split.width() - mail.max(calendar) - controls
            }
            mailrs_client::settings::MailColumn::Messages => self.nav.width() - reading - controls,
        };
        let (least, most) = column.limits();
        width.clamp(least, available.clamp(least, most))
    }

    pub fn new(app: &Rc<App>) -> Rc<MainWindow> {
        let (tool_requests, tool_calls) = async_channel::unbounded::<ToolRequest>();
        let window = Rc::new_cyclic(|weak: &Weak<MainWindow>| {
            let w = weak.clone();
            let d = weak.clone();
            let l = weak.clone();
            let f = weak.clone();
            let sidebar = Sidebar::new(
                move |mailbox| {
                    if let Some(win) = w.upgrade() {
                        win.show_mailbox(mailbox);
                    }
                },
                move |mailbox| d.upgrade().is_some_and(|win| win.drop_on(mailbox)),
                move |drop| {
                    if let Some(win) = l.upgrade() {
                        win.drop_label(drop);
                    }
                },
                move |collapsed| {
                    if let Some(win) = f.upgrade()
                        && let Some(app) = win.app.upgrade()
                    {
                        let mut layout = win.settings().sidebar;
                        layout.collapsed = collapsed;
                        app.change_settings(mailrs_client::settings::Change::Sidebar(layout));
                    }
                },
            );
            let (w, s) = (weak.clone(), weak.clone());
            let list = ThreadList::new(
                move |picked| {
                    if let Some(win) = w.upgrade() {
                        win.picked(picked);
                    }
                },
                move |query| {
                    if let Some(win) = s.upgrade() {
                        win.search_entered(query);
                    }
                },
            );
            let w = weak.clone();
            let conversation = ConversationView::new(move |action| {
                if let Some(win) = w.upgrade() {
                    let view = Rc::clone(&win.conversation);
                    win.act(&view, action);
                }
            });
            list.set_row_menu(&conversation.thread_menu());
            // `.mail-columns` lets style.css put the list column on the
            // window colour, as the mockup draws it, rather than the
            // sidebar shade an `AdwNavigationSplitView` pane takes by
            // default.
            let settings = app.settings();
            crate::ui::message_actions::list(&settings.message_actions);
            let nav = adw::NavigationSplitView::builder()
                .sidebar(&list.page)
                .content(&conversation.page)
                .css_classes(["mail-columns"])
                .sidebar_width_unit(adw::LengthUnit::Px)
                .min_sidebar_width(300.0)
                .max_sidebar_width(420.0)
                // The mockup's list is 392 px of the 1,184 left beside
                // the sidebar in a 1,440 px window.
                .sidebar_width_fraction(0.331)
                .build();
            if let Some(width) = settings.message_list_width {
                let width = f64::from(mailrs_client::settings::MailColumn::Messages.clamp(width));
                nav.set_max_sidebar_width(width.max(nav.min_sidebar_width()));
                nav.set_min_sidebar_width(width);
                nav.set_max_sidebar_width(width);
            }
            let content = list.page.child().expect("the list has its toolbar");
            list.page.set_child(None::<&gtk::Widget>);
            let (columns, owner, window) = (nav.downgrade(), Rc::downgrade(app), weak.clone());
            let (list_body, list_divider) = column_width::wrap(
                &content,
                &nav,
                mailrs_client::settings::MailColumn::Messages,
                move |width, save| {
                    let width = window.upgrade().map_or(width, |win| {
                        win.fit_column_width(mailrs_client::settings::MailColumn::Messages, width)
                    });
                    if let Some(nav) = columns.upgrade() {
                        let width = f64::from(width);
                        nav.set_max_sidebar_width(width.max(nav.min_sidebar_width()));
                        nav.set_min_sidebar_width(width);
                        nav.set_max_sidebar_width(width);
                    }
                    if save && let Some(app) = owner.upgrade() {
                        app.change_settings(mailrs_client::settings::Change::MailColumnWidth {
                            column: mailrs_client::settings::MailColumn::Messages,
                            width,
                        });
                    }
                    width
                },
            );
            list.page.set_child(Some(&list_body));
            nav.bind_property("collapsed", &list_divider, "visible")
                .invert_boolean()
                .sync_create()
                .build();
            let above = above::Above::new(
                &nav,
                &list.page,
                &conversation.page,
                &list_divider,
                list.header(),
                settings.message_list_height,
                above::Hooks {
                    save: Box::new({
                        let app = Rc::downgrade(app);
                        move |height| {
                            if let Some(app) = app.upgrade() {
                                app.change_settings(
                                    mailrs_client::settings::Change::MailListHeight(height),
                                );
                            }
                        }
                    }),
                    reveal: Box::new({
                        let list = Rc::downgrade(&list);
                        move || {
                            if let Some(list) = list.upgrade() {
                                list.reveal_selected();
                            }
                        }
                    }),
                    back: Box::new({
                        let list = Rc::downgrade(&list);
                        move || {
                            if let Some(list) = list.upgrade() {
                                list.focus_selected();
                            }
                        }
                    }),
                },
            );
            let (t, g, n, m) = (weak.clone(), weak.clone(), weak.clone(), weak.clone());
            let (read_settings, change_settings) = (Rc::downgrade(app), Rc::downgrade(app));
            let (contacts_app, push_app) = (Rc::downgrade(app), Rc::downgrade(app));
            let refresh_app = Rc::downgrade(app);
            let p = weak.clone();
            let calendar = CalendarView::new(
                Rc::clone(&app.core),
                move |read: &mut dyn FnMut(&Settings)| match read_settings.upgrade() {
                    Some(app) => app.settings_with(read),
                    None => read(&Settings::default()),
                },
                Hooks {
                    toast: Box::new(move |toast| {
                        if let Some(win) = t.upgrade() {
                            win.toasts.add_toast(toast);
                        }
                    }),
                    change: Box::new(move |change| {
                        if let Some(app) = change_settings.upgrade() {
                            app.change_settings(change);
                        }
                    }),
                    grant: Box::new(move |account_id| {
                        if let Some(win) = g.upgrade() {
                            win.grant_access(account_id);
                        }
                    }),
                    add_calendar: Box::new({
                        let win = weak.clone();
                        move || {
                            if let Some(win) = win.upgrade() {
                                win.present_add_account(Opening::Calendar);
                            }
                        }
                    }),
                    ask_permission: Box::new(move |account_id, permission| {
                        if let Some(win) = n.upgrade() {
                            win.ask_permission(account_id, permission, Occasion::Needed);
                        }
                    }),
                    contacts: Box::new(move || {
                        contacts_app
                            .upgrade()
                            .map(|app| app.contacts())
                            .unwrap_or_default()
                    }),
                    push: Box::new(move |account_id| {
                        if let Some(app) = push_app.upgrade() {
                            app.push_calendar(account_id);
                        }
                    }),
                    open_mail: Box::new(move |account_id, thread_id| {
                        if let Some(win) = m.upgrade() {
                            win.open_invitation_mail(account_id, thread_id);
                        }
                    }),
                    refresh: Box::new(move || {
                        if let Some(app) = refresh_app.upgrade() {
                            app.refresh_calendars();
                        }
                    }),
                    propose: Box::new(move |account_id, occurrence| {
                        if let Some(win) = p.upgrade() {
                            win.propose_for_event(account_id, occurrence);
                        }
                    }),
                    next_event: Box::new({
                        let win = weak.clone();
                        move || {
                            if let Some(win) = win.upgrade() {
                                win.refresh_next_event();
                            }
                        }
                    }),
                    waiting: Box::new({
                        let sidebar = Rc::downgrade(&sidebar);
                        move |count| {
                            if let Some(sidebar) = sidebar.upgrade() {
                                sidebar.set_waiting(count as i64);
                            }
                        }
                    }),
                    open_task: Box::new({
                        let win = weak.clone();
                        move |id| {
                            if let Some(win) = win.upgrade() {
                                win.show_task_by_id(id);
                            }
                        }
                    }),
                    tick_task: Box::new({
                        let win = weak.clone();
                        move |id| {
                            if let Some(win) = win.upgrade() {
                                win.tick_task_from_calendar(id);
                            }
                        }
                    }),
                },
            );
            // Each space asks for its own width only, so the calendar's
            // header never widens the mail's minimum, or the other way.
            let spaces = gtk::Stack::builder()
                .transition_type(gtk::StackTransitionType::Crossfade)
                .transition_duration(150)
                .hhomogeneous(false)
                .vhomogeneous(false)
                .build();
            spaces.add_named(&above.stack, Some("mail"));
            spaces.add_named(&calendar.page, Some("calendar"));
            let contacts = {
                let (search, open) = (weak.clone(), weak.clone());
                super::contacts::Contacts::new(
                    app,
                    super::contacts::Hooks {
                        search_mail: Box::new(move |addresses| {
                            if let Some(win) = search.upgrade() {
                                win.show_space(mailrs_client::settings::Space::Mail);
                                win.search(mailrs_client::contacts::page::mail_query(&addresses));
                            }
                        }),
                        open_thread: Box::new(move |account_id, thread_id| {
                            if let Some(win) = open.upgrade() {
                                win.open_invitation_mail(account_id, thread_id);
                            }
                        }),
                        birthdays_changed: Box::new({
                            let calendar = Rc::downgrade(&calendar);
                            move || {
                                if let Some(calendar) = calendar.upgrade() {
                                    calendar.contacts_changed();
                                }
                            }
                        }),
                    },
                )
            };
            spaces.add_named(&contacts.page, Some("contacts"));
            let tasks = {
                let (open, due) = (weak.clone(), weak.clone());
                super::tasks::Tasks::new(
                    app,
                    super::tasks::Hooks {
                        open_thread: Box::new(move |account_id, thread_id, reply| {
                            if let Some(win) = open.upgrade() {
                                win.open_invitation_mail(account_id, thread_id.clone());
                                if reply {
                                    win.reply_when_ready(account_id, thread_id);
                                }
                            }
                        }),
                        due_changed: Box::new(move |count| {
                            if let Some(win) = due.upgrade() {
                                win.sidebar.set_due(count);
                            }
                        }),
                        changed: Box::new({
                            let weak = weak.clone();
                            move || {
                                if let Some(win) = weak.upgrade() {
                                    win.refresh_task_strips();
                                    win.refresh_task_marks();
                                    win.calendar.reload();
                                    // A change in a reminder's time moves the next wake.
                                    if let Some(app) = win.app.upgrade() {
                                        app.check_event_reminders();
                                    }
                                }
                            }
                        }),
                    },
                )
            };
            spaces.add_named(&tasks.page, Some("tasks"));
            let files = super::files::FilesPage::new(
                Rc::clone(&app.core),
                Box::new({
                    let weak = weak.clone();
                    move |file| {
                        if let Some(win) = weak.upgrade() {
                            win.open_file_dialog(file);
                        }
                    }
                }),
            );
            spaces.add_named(&files.page, Some("files"));
            sidebar.connect_files({
                let weak = weak.clone();
                move || {
                    if let Some(win) = weak.upgrade() {
                        win.show_files();
                    }
                }
            });
            let split = adw::OverlaySplitView::builder()
                .sidebar_width_unit(adw::LengthUnit::Px)
                .sidebar(&sidebar.page)
                .content(&spaces)
                .css_classes(["inset-sidebar"])
                .min_sidebar_width(256.0)
                .max_sidebar_width(256.0)
                .sidebar_width_fraction(0.178)
                .build();
            if let Some(width) = settings.mailbox_width {
                let width = f64::from(mailrs_client::settings::MailColumn::Mailboxes.clamp(width));
                split.set_max_sidebar_width(width.max(split.min_sidebar_width()));
                split.set_min_sidebar_width(width);
                split.set_max_sidebar_width(width);
            }
            split.set_sidebar(None::<&gtk::Widget>);
            let (panes, owner, window) = (split.downgrade(), Rc::downgrade(app), weak.clone());
            let (sidebar_body, sidebar_divider) = column_width::wrap(
                &sidebar.page,
                &split,
                mailrs_client::settings::MailColumn::Mailboxes,
                move |width, save| {
                    let width = window.upgrade().map_or(width, |win| {
                        win.fit_column_width(mailrs_client::settings::MailColumn::Mailboxes, width)
                    });
                    if let Some(split) = panes.upgrade() {
                        let width = f64::from(width);
                        split.set_max_sidebar_width(width.max(split.min_sidebar_width()));
                        split.set_min_sidebar_width(width);
                        split.set_max_sidebar_width(width);
                    }
                    if save && let Some(app) = owner.upgrade() {
                        app.change_settings(mailrs_client::settings::Change::MailColumnWidth {
                            column: mailrs_client::settings::MailColumn::Mailboxes,
                            width,
                        });
                    }
                    width
                },
            );
            split.set_sidebar(Some(&sidebar_body));
            split
                .bind_property("collapsed", &sidebar_divider, "visible")
                .invert_boolean()
                .sync_create()
                .build();
            split
                .bind_property("collapsed", &list.sidebar_button, "visible")
                .sync_create()
                .build();
            split
                .bind_property("show-sidebar", &list.sidebar_button, "active")
                .bidirectional()
                .sync_create()
                .build();
            split
                .bind_property("collapsed", &calendar.sidebar_button, "visible")
                .sync_create()
                .build();
            split
                .bind_property("show-sidebar", &calendar.sidebar_button, "active")
                .bidirectional()
                .sync_create()
                .build();
            split
                .bind_property("collapsed", &files.sidebar_button, "visible")
                .sync_create()
                .build();
            split
                .bind_property("show-sidebar", &files.sidebar_button, "active")
                .bidirectional()
                .sync_create()
                .build();
            split
                .bind_property("collapsed", &tasks.sidebar_button, "visible")
                .sync_create()
                .build();
            split
                .bind_property("show-sidebar", &tasks.sidebar_button, "active")
                .bidirectional()
                .sync_create()
                .build();
            split
                .bind_property("collapsed", &contacts.sidebar_button, "visible")
                .sync_create()
                .build();
            split
                .bind_property("show-sidebar", &contacts.sidebar_button, "active")
                .bidirectional()
                .sync_create()
                .build();

            let w = weak.clone();
            let microsoft = super::add_account::signs_in_to_microsoft(&app.core);
            let (by_hand, exchange, calendar_alone) = (weak.clone(), weak.clone(), weak.clone());
            let import = weak.clone();
            let first_page = welcome::first_account_page(
                microsoft,
                move |tile| {
                    if let Some(win) = w.upgrade() {
                        win.present_add_account(match tile.browser() {
                            Some(browser) => Opening::Browser(browser),
                            None => Opening::Tile(tile),
                        });
                    }
                },
                move || {
                    if let Some(win) = by_hand.upgrade() {
                        win.present_add_account(Opening::ByHand);
                    }
                },
                move || {
                    if let Some(win) = exchange.upgrade() {
                        win.present_add_account(Opening::Exchange);
                    }
                },
                move || {
                    if let Some(win) = calendar_alone.upgrade() {
                        win.present_add_account(Opening::Calendar);
                    }
                },
                move || {
                    if let Some(win) = import.upgrade() {
                        win.import_mail();
                    }
                },
            );
            let (s, w) = (Rc::downgrade(app), weak.clone());
            let assistant = super::assistant::AssistantPane::new(
                Rc::clone(&app.core),
                tool_requests.clone(),
                move || s.upgrade().map(|a| a.settings()).unwrap_or_default(),
                move || {
                    if let Some(win) = w.upgrade() {
                        win.show_preferences_page("assistant");
                    }
                },
                {
                    let app = Rc::downgrade(app);
                    move |key| {
                        if let Some(app) = app.upgrade() {
                            app.change_settings(mailrs_client::settings::Change::AllowTool(key));
                        }
                    }
                },
                {
                    let app = Rc::downgrade(app);
                    move |change| {
                        if let Some(app) = app.upgrade() {
                            app.change_settings(change);
                        }
                    }
                },
                {
                    let weak = weak.clone();
                    move |action| {
                        if let Some(win) = weak.upgrade() {
                            win.analyze(&win.conversation, action);
                        }
                    }
                },
            );
            let toolbar_heights = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);
            let assistant_top_bar = super::top_bar(&assistant.header);
            if let Some(bar) = &assistant_top_bar {
                toolbar_heights.add_widget(bar);
            }
            conversation.group_toolbar_height(&toolbar_heights);
            calendar.group_toolbar_height(&toolbar_heights);
            let assistant_split = adw::OverlaySplitView::builder()
                .sidebar(&assistant.page)
                .content(&split)
                .sidebar_position(gtk::PackType::End)
                .show_sidebar(false)
                .min_sidebar_width(320.0)
                .max_sidebar_width(460.0)
                .sidebar_width_fraction(0.3)
                .pin_sidebar(true)
                .build();
            // Unpinned, libadwaita shows the sidebar again whenever the
            // window grows past a breakpoint, so the assistant would open
            // by itself after the window had been narrow. Pinned, it stays
            // as the person left it; narrowing the window still closes it.
            assistant_split.connect_collapsed_notify(|split| {
                if split.is_collapsed() {
                    split.set_show_sidebar(false);
                }
            });
            // Only the page on screen sets the width. Measured whole, the
            // hidden first-run page's row of provider tiles held the mail
            // at about 600 px, and a narrower window clipped it.
            let stack = gtk::Stack::builder()
                .transition_type(gtk::StackTransitionType::Crossfade)
                .hhomogeneous(false)
                .build();
            let room = {
                let least =
                    |widget: &gtk::Widget| widget.measure(gtk::Orientation::Horizontal, -1).0;
                let mailboxes = sidebar_body.clone().upcast::<gtk::Widget>().downgrade();
                let list_page = list.page.clone().upcast::<gtk::Widget>().downgrade();
                let panel = assistant.page.clone().upcast::<gtk::Widget>().downgrade();
                let sidebar_panes = split.downgrade();
                let stacks_on = Rc::downgrade(app);
                let (columns, reading, days) = (
                    nav.downgrade(),
                    Rc::downgrade(&conversation),
                    Rc::downgrade(&calendar),
                );
                // The window's buttons show in one header at a time, so
                // the widest seen stands for them wherever they are.
                let buttons = Cell::new(0);
                let contacts_on = Rc::downgrade(app);
                let tasks_on = Rc::downgrade(app);
                // The space needs the wider of the mail and the calendar,
                // so switching between them leaves the panes where they
                // are. The mail needs its list beside the conversation's
                // bar of buttons, whether or not they stack now: the room
                // decides from that width when they stack.
                arranged_room(&split, &assistant_split, &above, &conversation, move || {
                    let list = list_page.upgrade().map_or(0, |w| least(&w));
                    let stacks = stacks_on.upgrade().is_some_and(|a| {
                        a.settings().list_layout == mailrs_client::settings::ListLayout::Above
                    });
                    let (bar, bar_buttons) =
                        reading.upgrade().map_or((0, 0), |view| view.least_width());
                    // One above the other, the two need the wider one, and
                    // the column's saved width has no say.
                    // Ask for the least width that stacks too, so the
                    // mailboxes and the panel give way before the two do.
                    let mail = if stacks {
                        list.max(bar).max(room::ABOVE_LEAST_WIDTH)
                    } else {
                        bar + columns
                            .upgrade()
                            .map_or(list, |nav| list.max(nav.min_sidebar_width() as i32))
                    };
                    let (calendar, calendar_buttons) =
                        days.upgrade().map_or((0, 0), |view| view.least_width());
                    buttons.set(buttons.get().max(bar_buttons).max(calendar_buttons));
                    room::Needs {
                        mailboxes: mailboxes.upgrade().map_or(0, |w| least(&w)).max(
                            sidebar_panes
                                .upgrade()
                                .map_or(0, |split| split.min_sidebar_width() as i32),
                        ),
                        // Contacts folds to its list alone, so it asks for
                        // little and leaves the mailboxes in view.
                        space: match contacts_on
                            .upgrade()
                            .is_some_and(|a| a.contacts_visible.get())
                            || tasks_on.upgrade().is_some_and(|a| a.tasks_visible.get())
                        {
                            true => 340,
                            false => mail.max(calendar),
                        },
                        columns: mail,
                        bar,
                        controls: buttons.get(),
                        panel: panel
                            .upgrade()
                            .map_or(0, |w| least(&w))
                            .max(room::PANEL_LEAST),
                        list_alone: contacts_on.upgrade().is_some_and(|a| {
                            a.settings().list_layout
                                == mailrs_client::settings::ListLayout::FullWidth
                        }),
                        above: stacks,
                    }
                })
            };
            stack.add_named(&room, Some("mail"));
            stack.add_named(&first_page, Some("first-account"));
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            // The bell sits in the mail list, which the first-account page has
            // not got, so there the keyring notice goes across the top.
            let keyring_banner = adw::Banner::builder()
                .use_markup(true)
                .title(crate::keyring_plug::notice_markup())
                .button_label(gettext("Copy Command"))
                .build();
            crate::ui::hide_when_closed(&keyring_banner);
            content.append(&keyring_banner);
            content.append(&stack);
            stack.set_vexpand(true);
            let toasts = adw::ToastOverlay::new();
            toasts.set_child(Some(&content));
            let remembered = settings.window_size;
            let (width, height) = remembered.map_or((1320, 840), |size| size.fit(monitor_size()));
            let window = adw::Window::builder()
                .title(if app.core.demo {
                    gettext("Penguin Mail (Demo)")
                } else {
                    gettext("Penguin Mail")
                })
                .default_width(width)
                .default_height(height)
                .maximized(remembered.is_some_and(|size| size.maximized))
                .width_request(360)
                .height_request(480)
                .content(&toasts)
                .build();
            // Whether the mailboxes fold, the assistant slides over the
            // space and the list stacks over the conversation follow from
            // the widths the panes need (room.rs), not from fixed
            // breakpoints: those drifted from what the panes needed, and
            // libadwaita clips a pane that does not fit.
            // The calendar's header folds its own view switch when short
            // of room (calendar/header.rs).
            let narrow = adw::Breakpoint::new(
                adw::BreakpointCondition::parse("max-width: 620sp").expect("valid breakpoint"),
            );
            // A window applies one breakpoint at a time, the last that fits.
            let tight = adw::Breakpoint::new(
                adw::BreakpointCondition::parse("max-width: 460sp").expect("valid breakpoint"),
            );
            window.add_breakpoint(narrow);
            window.add_breakpoint(tight.clone());
            // From one to the other only what differs changes, so a button
            // that stays where it is keeps the keyboard focus.
            let (calendar_fits, list_fits) = (Rc::clone(&calendar), Rc::clone(&list));
            window.connect_current_breakpoint_notify(move |window| {
                let now = window.current_breakpoint();
                let is_tight = now.as_ref() == Some(&tight);
                calendar_fits.set_narrow(now.is_some());
                if !is_tight {
                    list_fits.set_tight(false);
                }
                list_fits.set_narrow(now.is_some());
                if is_tight {
                    list_fits.set_tight(true);
                }
            });
            // `MAILRS_DEMO_SIZE=WxH` sizes the demo's window for a
            // screenshot, where no window manager would.
            if app.core.demo
                && let Ok(size) = std::env::var("MAILRS_DEMO_SIZE")
                && let Some((width, height)) = size.split_once('x')
                && let (Ok(width), Ok(height)) = (width.parse(), height.parse())
            {
                window.set_default_size(width, height);
            }
            // A Linux window manager fits a new window to the screen; on
            // Windows nothing does, so a 1280x800 laptop would lose the
            // window's right edge and its buttons under the taskbar.
            #[cfg(windows)]
            if let Some(monitor) = gtk::gdk::Display::default()
                .and_then(|display| display.monitors().item(0))
                .and_downcast::<gtk::gdk::Monitor>()
            {
                // Windows lists the primary monitor first, and places a new
                // window a little in from the corner, so a tenth is kept free.
                let area = gdk4_win32::Win32Monitor::workarea(&monitor);
                let (width, height) = window.default_size();
                window.set_default_size(
                    width.min(area.width() * 9 / 10),
                    height.min(area.height() * 9 / 10),
                );
            }

            let actions = gio::SimpleActionGroup::new();
            window.insert_action_group("win", Some(&actions));
            // A plain adw::Window, unlike GtkApplicationWindow, does not
            // reach the application's own actions. The update banner, menu
            // entry and About button all run app.* actions.
            window.insert_action_group("app", Some(&app.gio));
            track_dark_class(&window);
            MainWindow {
                window,
                actions,
                app: Rc::downgrade(app),
                core: Rc::clone(&app.core),
                toasts,
                in_flight: in_flight::InFlight::default(),
                toast_on_screen: in_flight::ToastOnScreen::default(),
                notices: RefCell::default(),
                goa_banner_reads: Cell::new(0),
                sequence: Cell::new(None),
                update_menu: gio::Menu::new(),
                about: RefCell::new(None),
                contacts,
                tasks,
                preferences: RefCell::new(None),
                import_open: Cell::new(false),
                keyring_banner,
                stack,
                split,
                spaces,
                nav,
                files,
                above,
                calendar,
                space_restored: Cell::new(false),
                startup_account_applied: Cell::new(false),
                sidebar,
                list,
                conversation,
                listing: Rc::new(ListingRun::new(
                    app.settings_with(|s| s.default_category),
                    Rc::new(searching::ListPane(weak.clone())),
                    Rc::new(mailrs_client::listing::core_lists::CoreLists::new(
                        Rc::clone(&app.core),
                        Rc::new(crate::app::GlibClock),
                    )),
                )),
                accounts_read: RefCell::new(None),
                authorizing: Cell::new(false),
                sign_in_url: RefCell::new(None),
                answer_waits: Cell::new(false),
                emptying: Cell::new(false),
                reading: RefCell::default(),
                assistant,
                assistant_split,
                assistant_window: RefCell::new(None),
                toolbar_heights,
                assistant_top_bar,
                categories: categories::CategoryBar::new(
                    app.settings_with(|s| s.default_category),
                    &Category::ALL,
                ),
                focus: categories::CategoryBar::new(Category::Focused, &Category::FOCUS),
                follow_up: followup::FollowUpBanner::new(),
                pictures: Rc::new(pictures::Pictures::new(Rc::clone(&app.core))),
                image_senders: RefCell::new(Vec::new()),
                detached: RefCell::new(Vec::new()),
                previews: previews::Previews::default(),
                undo_sends: RefCell::new(scheduled::UndoSends::default()),
                next_up: RefCell::new(None),
                moving_pick: Cell::new(false),
                next_card: across::next_card(weak.clone()),
            }
        });
        if window.core.demo {
            window.sidebar.start_expanded.set(Some(true));
        }
        let weak = Rc::downgrade(&window);
        if let Some(arrow) = window.conversation.label_arrow() {
            arrow.set_create_popup_func(move |button| {
                if let Some(win) = weak.upgrade() {
                    let reach = win.reach(&win.conversation);
                    let accounts = reach.targets.iter().map(|t| t.account_id);
                    win.word_filing(&win.conversation, accounts);
                    win.gate(&win.scene());
                    button.set_popover(Some(&win.label_popover()));
                }
            });
        }
        let weak = Rc::downgrade(&window);
        window
            .conversation
            .tag_button
            .set_create_popup_func(move |button| {
                if let Some(win) = weak.upgrade() {
                    button.set_popover(Some(&win.tag_popover()));
                }
            });
        // Both header buttons run the same toggle_assistant path as
        // Ctrl+J and the menu (R12); the panel's own show-sidebar keeps
        // them in the pressed state it puts on screen, whatever opened
        // or closed it.
        let weak = Rc::downgrade(&window);
        window
            .conversation
            .assistant_toggle
            .connect_clicked(move |_| {
                if let Some(win) = weak.upgrade() {
                    win.toggle_assistant();
                }
            });
        let weak = Rc::downgrade(&window);
        window.calendar.assistant_toggle.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.toggle_assistant();
            }
        });
        let weak = Rc::downgrade(&window);
        window
            .assistant_split
            .connect_show_sidebar_notify(move |split| {
                if let Some(win) = weak.upgrade() {
                    win.sync_assistant_toggle();
                }
                if let Some(room) = split.parent().and_downcast::<room::Room>() {
                    room.rearrange();
                }
            });
        let weak = Rc::downgrade(&window);
        window.assistant.detach.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                if win.assistant_window.borrow().is_some() {
                    win.dock_assistant(true);
                } else {
                    win.detach_assistant();
                }
            }
        });
        let weak = Rc::downgrade(&window);
        window.assistant.close.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.assistant_split.set_show_sidebar(false);
            }
        });
        let weak = Rc::downgrade(&window);
        window
            .assistant_split
            .connect_collapsed_notify(move |split| {
                if let Some(win) = weak.upgrade() {
                    win.assistant.close.set_visible(
                        split.is_collapsed() && win.assistant_window.borrow().is_none(),
                    );
                }
            });
        // Rows ask for photos as they bind and redraw themselves; an open
        // conversation is drawn again once its senders' photos arrive.
        let photos = app.photos();
        window.list.set_photos(Rc::clone(&photos));
        let logos = app.logos();
        window.list.set_logos(Rc::clone(&logos));
        let settings = window.settings();
        window.sidebar.set_tasks_enabled(settings.tasks_enabled);
        window
            .conversation
            .set_tasks_enabled(settings.tasks_enabled);
        window.conversation.set_toolbar(settings.toolbar.as_deref());
        window.list.set_pull_to_refresh(settings.pull_to_refresh);
        mailrs_client::booking_reader::apply(&settings, window.core.demo);
        crate::ui::thread_row::show_booking_marks(settings.show_booking_cards);
        window.list.set_appearance(
            settings.preview_lines,
            settings.list_density,
            settings.bold_unread,
            settings.bold_senders,
            settings.show_avatars,
            settings.show_protection,
        );
        window.dress_season();
        window
            .sidebar
            .next
            .corner
            .allow(!window.split.is_collapsed());
        let weak = Rc::downgrade(&window);
        window.split.connect_collapsed_notify(move |split| {
            if let Some(win) = weak.upgrade() {
                win.sidebar.next.corner.allow(!split.is_collapsed());
            }
        });
        window.greet_season();
        // A session left open across a holiday's edge changes dress when the
        // local day does. The minute poll also catches a wake from suspend,
        // which a timer to midnight would sleep through.
        let weak = Rc::downgrade(&window);
        let day = Cell::new(super::seasonal::today());
        glib::timeout_add_seconds_local(60, move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let today = super::seasonal::today();
            if day.replace(today) != today {
                win.dress_season();
                win.greet_season();
                if let Some(app) = win.app.upgrade() {
                    app.dress_tray();
                }
            }
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(&window);
        window.list.connect_previews(move |targets| {
            if let Some(window) = weak.upgrade() {
                window.listing.previews(targets);
            }
        });
        let weak = Rc::downgrade(&window);
        photos.on_uri(move |_| match weak.upgrade() {
            Some(win) => {
                win.reopen_for_photos();
                true
            }
            None => false,
        });
        let weak = Rc::downgrade(&window);
        logos.on_uri(move |_| match weak.upgrade() {
            Some(win) => {
                win.reopen_for_photos();
                true
            }
            None => false,
        });
        let weak = Rc::downgrade(&window);
        window.list.connect_open(move |row| {
            if let Some(win) = weak.upgrade() {
                win.open_in_window(row);
            }
        });
        let weak = Rc::downgrade(&window);
        window.list.connect_row_buttons(
            {
                let weak = weak.clone();
                move |row| {
                    weak.upgrade()
                        .map(|win| win.row_buttons(row))
                        .unwrap_or_default()
                }
            },
            {
                let weak = weak.clone();
                move |row, button| {
                    if let Some(win) = weak.upgrade() {
                        win.press_row(row, button);
                    }
                }
            },
        );
        window.list.connect_more(move || {
            if let Some(win) = weak.upgrade() {
                win.listing.scrolled_to_end();
            }
        });
        window.install_actions();
        window.install_arrange_actions();
        // The assistant's tool calls, one at a time, on this thread.
        let weak = Rc::downgrade(&window);
        glib::spawn_future_local(async move {
            while let Ok(request) = tool_calls.recv().await {
                // Stop drops the receiver of every call still queued, and
                // those calls must not run afterwards.
                if request.reply.is_closed() {
                    continue;
                }
                let Some(win) = weak.upgrade() else { break };
                let outcome = win
                    .run_tool(
                        &request.name,
                        request.input,
                        request.picked_files,
                        false,
                        Some(&request.reply),
                    )
                    .await;
                let _ = request.reply.send(outcome).await;
            }
        });
        window.install_follow_ups();
        window.install_categories();
        window.install_search_typing();
        window.offer_summary();
        window.sync_assistant_toggle();
        window.install_undo_send();
        window.install_next_event();
        let labels_of = Rc::downgrade(&window);
        super::search_suggest::attach(&window.list.search_entry, app.contacts(), move || {
            let Some(win) = labels_of.upgrade() else {
                return Vec::new();
            };
            let mut names: Vec<String> = win
                .labels()
                .values()
                .flatten()
                .filter(|l| l.kind == mailrs_domain::LabelKind::User)
                .map(|l| l.name.clone())
                .collect();
            names.sort_by_key(|n| n.to_lowercase());
            names.dedup();
            names
        });
        window.install_menu();
        window.install_keys();
        window.install_spaces();
        if let Some(filter) = app.filter() {
            window.conversation.set_filter(filter);
        }
        window
            .conversation
            .set_zoom(app.settings_with(|s| s.text_size.zoom()));
        window
            .conversation
            .set_hidden_lists(app.settings_with(|s| s.hidden_list_notices.clone()));
        app.unread()
            .show_in(Box::new(ShownCounts(Rc::downgrade(&window))));
        window.refresh_accounts(Reload::Yes);
        window.reload_image_senders();
        window.check_keyring_plug();
        let weak = Rc::downgrade(&window);
        window.keyring_banner.connect_button_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                win.press_notice(notices::Act::CopyCommand);
            }
        });
        // Copies another program opened in an earlier run have had their
        // chance; nothing else deletes them.
        // The handle is dropped; the sweep runs on to the end regardless.
        drop(gio::spawn_blocking(|| previews::sweep(&previews::folder())));
        window
    }

    pub fn present(&self) {
        self.window.present();
    }

    pub fn is_active(&self) -> bool {
        self.window.is_active() && self.window.is_visible()
    }

    /// The conversation the person is looking at in this window, if any.
    pub fn viewed(&self) -> Option<Target> {
        if !self.conversation.is_viewed() {
            return None;
        }
        self.conversation.read(OpenThread::target)
    }

    /// Shows where an update stands, or takes its notice down when nothing
    /// does. Each state's button runs an app action.
    fn show_update(self: &Rc<Self>, state: &crate::update::State) {
        if let Some(about) = self.about.borrow().as_ref() {
            about.show_update(state);
        }
        let shown = crate::update::shown(state);
        self.update_menu.remove_all();
        self.update_menu
            .append(Some(&shown.menu.label), shown.menu.action);
        match shown.banner {
            Some(news) => {
                let stage = match state {
                    crate::update::State::Available(_) => 0,
                    crate::update::State::Installing(_) => 1,
                    crate::update::State::Installed(_) => 2,
                    _ => 3,
                };
                self.notices
                    .borrow_mut()
                    .put(notices::Item::update(&news, stage));
            }
            None => self.notices.borrow_mut().remove(notices::Kind::Update),
        }
        self.redraw_notices();
    }

    pub(crate) fn toast(&self, text: &str) {
        self.toast_overlay().add_toast(
            adw::Toast::builder()
                .title(toast_title(text))
                .timeout(4)
                .build(),
        );
    }

    /// Toasts a failure. `said` is `gettext` of the sentence, with
    /// `{reason}` where the error goes.
    fn failed(&self, said: &str, err: &impl std::fmt::Display) {
        self.toast(&with_reason(said, err, &[]));
    }

    // ---- Engine events -------------------------------------------------

    fn handle(self: &Rc<Self>, event: &ChangeEvent) {
        if self.files_up() {
            self.files.refresh();
        }
        match event {
            // An account going offline and back changes the banner and the
            // sidebar, not the rows. Listing again would cost a Gmail
            // search for every folder and search on screen.
            ChangeEvent::AccountStateChanged { account_id, state } => {
                self.refresh_accounts(Reload::No);
                if *state == AccountState::Ok {
                    self.account_ready_for_threads(*account_id);
                }
            }
            ChangeEvent::LabelsChanged { .. } => self.refresh_accounts(Reload::Yes),
            ChangeEvent::LabelsPlaced { .. } => {}
            // `handle` refreshes the page for any change.
            ChangeEvent::FilesChanged { .. } => {}
            ChangeEvent::ThreadsChanged {
                account_id,
                thread_ids,
            } => {
                let changed: Vec<_> = thread_ids
                    .iter()
                    .map(|id| (*account_id, id.clone()))
                    .collect();
                self.listing.changed(changed.clone());
                // Open conversations need the same metadata update as the list.
                let named: HashSet<_> = changed.into_iter().collect();
                self.refresh_open_threads(move |account_id, thread_id| {
                    named.contains(&(account_id, thread_id.to_string()))
                });
            }
            ChangeEvent::NewMail { .. } => self.listing.everything(),
            ChangeEvent::WriteFailed { message, .. } => self.toast(message),
            // Gmail can hold a bulk change up for the best part of a
            // minute. Say so, or the window looks stuck and the reader
            // presses Delete again.
            ChangeEvent::WaitingOnGmail { message, .. } => self.toast(message),
            // The first archive on a server without an Archive folder made
            // one. Say so once; the LabelsChanged sent with it redraws the
            // sidebar.
            ChangeEvent::ArchiveMade { account_id, name } => {
                if let Some(account) = self.account(*account_id) {
                    self.toast(&mailrs_client::notices::archive_made(&account, name));
                }
            }
        }
    }

    /// The network came back: an IMAP account looked at offline gets its
    /// look for a JMAP session now. The sidebar is built again only when
    /// one turned up, since a rebuild closes any menu open in it.
    pub(crate) fn network_back(self: &Rc<Self>) {
        let (looker, accounts) = (Rc::clone(self), self.accounts());
        glib::spawn_future_local(async move {
            if looker.core.look_for_jmap(accounts).await {
                looker.refresh_accounts(Reload::No);
            }
        });
    }

    /// Re-reads the accounts and their labels, and with [`Reload::Yes`]
    /// lists the mailbox again. A remote mailbox lists through Gmail, so
    /// only a change that can alter its rows is worth that.
    fn refresh_accounts(self: &Rc<Self>, reload: Reload) {
        let this = Rc::clone(self);
        let read = async move { this.read_accounts(reload).await }
            .boxed_local()
            .shared();
        *self.accounts_read.borrow_mut() = Some(read.clone());
        glib::spawn_future_local(read);
    }

    /// Reads the accounts and their labels and redraws what shows them.
    async fn read_accounts(self: &Rc<Self>, reload: Reload) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let data = match app.reload_accounts().await {
            Ok(data) => data,
            Err(err) => {
                return self.failed(&gettext("Could not read accounts: {reason}"), &err);
            }
        };
        // The demo shows the first-run page on request, for screenshots.
        let first_run = self.core.demo && std::env::var_os("MAILRS_DEMO_FIRST_RUN").is_some();
        // Imported mail alone is still mail to read.
        let signed_in = data
            .iter()
            .any(|(a, _)| a.provider.is_account() || a.serves_mail());
        let page = if !signed_in || first_run {
            "first-account"
        } else {
            "mail"
        };
        self.stack.set_visible_child_name(page);
        self.show_keyring_banner();
        let live: HashSet<AccountId> = data.iter().map(|(a, _)| a.id).collect();
        // Any account can need to sign in again, a calendar account too.
        let linked = data.iter().any(|(a, _)| {
            app.google_sign_in(a.id)
                .is_some_and(|s| s.on_online_accounts())
        });
        if let Some(changes) = self.core.set_goa_linked(linked) {
            let on_change = self.goa_changed();
            glib::spawn_future_local(async move {
                while changes.recv().await.is_ok() {
                    on_change();
                }
            });
        }
        let reauth = data
            .iter()
            .map(|(a, _)| a)
            .find(|a| self.wants_sign_in_banner(a))
            .cloned();
        // A calendar account has no mailboxes, so the mail sidebar and
        // everything worded by what the accounts offer for mail is built
        // from the accounts that have mail. The calendar lists every
        // account, so the others are kept aside for it.
        let (data, calendar_accounts): (Vec<_>, Vec<_>) =
            data.into_iter().partition(|(a, _)| a.serves_mail());
        // Every folder, the hidden ones too: mail filed in one is still there.
        self.list
            .set_folders(Folders::new(data.iter().map(|(account, labels)| {
                (
                    account.id,
                    labels.as_slice(),
                    self.offers(account.id).labels,
                )
            })));
        self.listing.accounts_live(&live);
        let mailboxes = data
            .iter()
            .flat_map(|(account, labels)| {
                labels
                    .iter()
                    .map(move |label| (account.id, label.id.clone()))
            })
            .collect();
        self.listing.mailboxes_live(&mailboxes);
        // A label deleted elsewhere, by the assistant or in the browser,
        // leaves the window on a mailbox that is no longer there, so the
        // inbox takes over as it does for a signed-out account.
        let still_there = mailrs_client::listing::on_screen::still_there(&self.shown(), &data);
        let vanished = self
            .listing
            .transition(|screen| screen.accounts_read(still_there));
        let settings = self.settings();
        let not_downloading = self
            .core
            .read(mailrs_store::pop3::accounts_failing)
            .await
            .map(|ids| ids.into_iter().collect())
            .unwrap_or_default();
        // The sidebar leaves out what the account hides, such as an IMAP
        // folder nobody subscribes to; everything else here still knows it.
        let data = data
            .into_iter()
            .map(|(account, labels)| {
                let hidden = app.hidden_labels(account.id);
                let shown = labels.into_iter().filter(|l| !hidden.contains(&l.id));
                (account, shown.collect())
            })
            .collect();
        let (data, extras) = self.arrange(data, &settings, not_downloading, self.core.switchable());
        // Each IMAP account is looked at once a run; finding a JMAP
        // session for one rebuilds its row with Switch to JMAP.
        let imap: Vec<Account> = data.iter().map(|(a, _)| a.clone()).collect();
        let looker = Rc::clone(self);
        glib::spawn_future_local(async move {
            if looker.core.look_for_jmap(imap).await {
                looker.refresh_accounts(Reload::No);
            }
        });
        self.list.set_vips(settings.vips.keys().cloned().collect());
        let mailbox = self.shown();
        if !matches!(mailbox, Mailbox::Search { .. }) {
            self.sidebar
                .rebuild(&data, &extras, &mailbox, |id| self.offers(id));
        }
        // A search on screen skips the rebuild above, but an account's own
        // heading row still needs its Rules, Hide My Email and Automatic
        // Reply gated again when the account starts mid-search.
        self.sidebar.regate(|id| self.offers(id));
        if !data.is_empty()
            && !self.startup_account_applied.replace(true)
            && matches!(self.shown(), Mailbox::Unified(crate::ui::Standard::Inbox))
            && let Some(email) =
                settings.preferred_account(mailrs_client::settings::AccountUse::Startup)
            && let Some((account, _)) = data
                .iter()
                .find(|(account, _)| account.email.eq_ignore_ascii_case(email))
        {
            self.show_inbox_of(account.id);
        }
        // This runs when an account starts, so what the open
        // conversations offer is read again here.
        self.follow_gates();
        self.list
            .set_show_accounts(mailbox.account().is_none() && data.len() > 1);
        self.list.set_show_folders(mailbox.shows_folders());
        let sign_in = reauth.as_ref().map(|account| {
            let through_browser = self
                .app
                .upgrade()
                .is_some_and(|app| app.signs_in_through_browser(account.id));
            notices::Item::sign_in(account.id, &account.email, through_browser)
        });
        self.notices.borrow_mut().replace_group(
            |k| matches!(k, notices::Kind::SignIn(_)),
            sign_in.into_iter().collect(),
        );
        self.redraw_notices();
        match vanished {
            // Showing the inbox lists it, so it is not listed again below.
            Some(redraw) => self.listing.carry(redraw),
            None => {
                self.follow_categories();
                if reload == Reload::Yes {
                    self.listing.reload();
                }
            }
        }
        self.refresh_counts();
        // app.reload_accounts already read every account's consent in the
        // same pass as the accounts themselves, so this costs no round
        // trip of its own and settles with everything else above.
        let mut accounts: Vec<Account> = data.iter().map(|(a, _)| a.clone()).collect();
        self.refresh_goa_banner();
        self.rebuild_grant_banners(&accounts, &app.consent());
        self.rebuild_storage_banners();
        // The mail accounts in the sidebar's order, then the calendar
        // accounts, which the mail sidebar has no place for.
        accounts.extend(calendar_accounts.into_iter().map(|(account, _)| account));
        self.rebuild_certificate_banners(&accounts);
        self.accounts_for_calendar(&accounts);
    }

    /// Asks snapd whether the snap can reach the keyring, and puts a
    /// notice across the top of the window while it cannot. The app asks
    /// again each time the window is presented, and takes the notice down
    /// once the plug is connected. Outside a snap this asks nothing.
    /// `MAILRS_DEMO_KEYRING_UNPLUGGED` shows the notice in the demo.
    pub fn check_keyring_plug(self: &Rc<Self>) {
        let unplugged_demo =
            self.core.demo && std::env::var_os("MAILRS_DEMO_KEYRING_UNPLUGGED").is_some();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let plug = crate::keyring_plug::check(unplugged_demo).await;
            let Some(win) = weak.upgrade() else { return };
            if plug.wants_notice() {
                win.show_keyring_notice();
            } else {
                win.notices.borrow_mut().remove(notices::Kind::Keyring);
                win.redraw_notices();
            }
        });
    }

    fn show_keyring_notice(self: &Rc<Self>) {
        // A later check puts the same notice up again; a Hide stays.
        self.notices.borrow_mut().put(notices::Item::keyring());
        self.redraw_notices();
    }

    /// Brings the Grant Access notices in line with `accounts` and
    /// `consent`: one per account whose own scopes leave something out
    /// and that has never been asked for everything. The notice opens the
    /// browser only when its button is pressed; nothing here does at start
    /// or from the tray.
    fn rebuild_grant_banners(
        self: &Rc<Self>,
        accounts: &[Account],
        consent: &HashMap<AccountId, mailrs_store::accounts::Consent>,
    ) {
        let wanted: Vec<notices::Item> = accounts
            .iter()
            .filter(|account| {
                let sign_in = self
                    .app
                    .upgrade()
                    .and_then(|a| a.google_sign_in(account.id));
                // An Online Accounts account has notices of its own that
                // name what Online Accounts needs.
                if sign_in.as_ref().is_some_and(|s| s.on_online_accounts()) {
                    return false;
                }
                let withheld = self.withheld(account.id);
                let asked = consent.get(&account.id).and_then(|c| c.asked.as_deref());
                let own = mailrs_client::permission::own_scopes(account.provider, sign_in.as_ref());
                mailrs_client::permission::wants_banner(withheld, asked, own)
            })
            .map(|account| {
                let missing =
                    mailrs_client::permission::withheld_permissions(self.withheld(account.id));
                tracing::debug!(account = account.id, ?missing, "a Grant Access notice");
                notices::Item::grant(
                    account.id,
                    &mailrs_client::permission::grant_bar_title(
                        &account.email,
                        &missing,
                        account.provider,
                    ),
                )
            })
            .collect();
        self.notices
            .borrow_mut()
            .replace_group(|k| matches!(k, notices::Kind::Grant(_)), wanted);
        self.redraw_notices();
    }

    /// One notice per account that waits for a certificate review.
    fn rebuild_certificate_banners(self: &Rc<Self>, accounts: &[Account]) {
        let waiting = accounts
            .iter()
            .filter(|a| mailrs_client::certificate::waits(a))
            .map(|a| notices::Item::certificate(a.id, &a.email))
            .collect();
        self.notices
            .borrow_mut()
            .replace_group(|k| matches!(k, notices::Kind::Certificate(_)), waiting);
        self.redraw_notices();
    }

    /// Shows the certificate `account_id` waits on. On Accept it is kept
    /// and the account connects again at once.
    pub fn review_certificate(self: &Rc<Self>, account_id: AccountId) {
        let Some(issue) = mailrs_sync::certificate::pending(account_id) else {
            // The app started with the account waiting; connecting again
            // finds the certificate.
            self.core.poke(account_id);
            return;
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if !super::certificate::ask(&this.window, &issue).await {
                return;
            }
            match this.core.accept_certificate(account_id, &issue).await {
                Ok(()) => {
                    tracing::info!(
                        account = account_id,
                        sha256 = %mailrs_tls::to_hex(&issue.fingerprint()),
                        "accepted a server certificate"
                    );
                    // The calendar reads again within seconds; the address
                    // books wait up to an hour unless asked.
                    if let Some(app) = this.app.upgrade() {
                        app.refresh_contacts(false);
                    }
                }
                Err(err) => {
                    tracing::warn!(account = account_id, error = %err, "could not keep the certificate");
                    this.toasts
                        .add_toast(adw::Toast::new(&gettext("Could not keep the certificate")));
                }
            }
        });
    }

    /// Whether `account` gets the Sign In notice: it needs to sign in again
    /// and does not read through Online Accounts, whose notice says what
    /// that needs. `MAILRS_DEMO_SIGN_IN_AGAIN` asks the demo's first account.
    fn wants_sign_in_banner(&self, account: &Account) -> bool {
        (account.state == AccountState::NeedsReauth
            || (self.core.demo
                && account.id == 1
                && std::env::var_os("MAILRS_DEMO_SIGN_IN_AGAIN").is_some()))
            && !self
                .app
                .upgrade()
                .and_then(|app| app.google_sign_in(account.id))
                .is_some_and(|sign_in| sign_in.on_online_accounts())
    }

    /// What the Online Accounts watch calls when something changed.
    fn goa_changed(self: &Rc<Self>) -> impl Fn() + 'static {
        let weak = Rc::downgrade(self);
        move || {
            if let Some(win) = weak.upgrade() {
                win.refresh_goa_banner();
            }
        }
    }

    fn refresh_goa_banner(self: &Rc<Self>) {
        // Only the latest of overlapping refreshes shows what it read.
        let generation = self.goa_banner_reads.get() + 1;
        self.goa_banner_reads.set(generation);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let notices = this.core.goa_notices().await;
            if this.goa_banner_reads.get() != generation {
                return;
            }
            let shown = notices.first().map(mailrs_client::goa_notice::shown);
            let mut notices = this.notices.borrow_mut();
            match shown {
                Some(content) => notices.put(notices::Item::goa(&content)),
                None => notices.remove(notices::Kind::Goa),
            }
            drop(notices);
            this.redraw_notices();
        });
    }

    /// A button on the Online Accounts banner.
    fn press_goa_banner(self: &Rc<Self>, action: mailrs_client::goa_notice::Action) {
        match action {
            mailrs_client::goa_notice::Action::OpenOnlineAccounts => {
                glib::spawn_future_local(async {
                    if let Err(err) = crate::goa::open_online_accounts().await {
                        tracing::warn!(error = %err, "could not open Online Accounts");
                    }
                });
            }
        }
    }

    /// Asks the app's unread counts again; they come back through
    /// `show_counts` with the tray's and the Dock's.
    fn refresh_counts(self: &Rc<Self>) {
        if let Some(app) = self.app.upgrade() {
            app.unread().changed();
        }
    }

    /// What the sidebar, the space badge and the category switcher show.
    fn show_counts(&self, counted: &Counted) {
        self.sidebar.set_counts(&counted.counts);
        self.sidebar.set_unread(counted.all_inboxes());
        self.set_follow_up_count(counted.of(&Mailbox::FollowUp) as usize);
        self.set_category_counts(&counted.counts.categories);
    }

    // ---- Mailboxes and the thread list ---------------------------------

    /// The accounts a listing may read, in sidebar order.
    fn scope(&self) -> Scope {
        Scope::of_mail_accounts(&self.accounts())
    }

    /// The settings that change what the mailbox on screen lists.
    fn view(&self) -> View {
        self.view_of(&self.shown(), self.listing.category())
    }

    /// The settings that change what `mailbox` lists, with `category`
    /// chosen in the inbox.
    fn view_of(&self, mailbox: &Mailbox, category: Category) -> View {
        let category = self.shows_categories(mailbox).then_some(category);
        self.settings_with(|settings| View {
            filter: Default::default(),
            threading: settings.threading,
            category,
            follow_ups: settings.suggest_follow_ups,
            now: chrono::Utc::now().timestamp_millis(),
            limit: None,
            sort: settings.list_sort,
        })
    }

    /// The mailbox on screen.
    fn shown(&self) -> Mailbox {
        self.listing.mailbox()
    }

    /// Whether the list on screen holds only unread mail, so reading a
    /// message would take it out.
    fn lists_unread_only(&self) -> bool {
        self.list.filters.get().unread
            || matches!(self.shown(), Mailbox::Smart(smart)
                if smart.match_all && smart.conditions.iter().any(|c| c.field == mailrs_domain::smart::Field::Unread))
    }

    /// Puts one account's inbox on screen and selects its sidebar row.
    pub fn show_inbox_of(self: &Rc<Self>, account_id: AccountId) {
        self.show_mail();
        let inbox = Mailbox::Standard {
            account_id,
            which: crate::ui::Standard::Inbox,
        };
        self.sidebar.select(&inbox);
        self.show_mailbox(inbox);
    }

    /// Puts `mailbox` on screen.
    fn show_mailbox(self: &Rc<Self>, mailbox: Mailbox) {
        self.leave_files();
        let search_open = self.list.search_open();
        self.listing
            .change(|screen| Some(screen.show(mailbox, search_open)));
    }

    /// Carries out what a change to the mailbox on screen left stale,
    /// apart from listing it, which the listing run does.
    fn redraw(self: &Rc<Self>, redraw: &Redraw) {
        match &redraw.sidebar {
            Some(on_screen::Sidebar::Select(mailbox)) => self.sidebar.select(mailbox),
            Some(on_screen::Sidebar::Clear) => self.sidebar.clear_selection(),
            None => {}
        }
        if redraw.close_search {
            self.list.close_search();
        }
        if let Some((title, subtitle)) = &redraw.title {
            self.list.set_title(title, subtitle);
        }
        if redraw.leave {
            self.list.unselect();
            self.conversation.leave();
            self.nav.set_show_content(false);
            if self.split.is_collapsed() {
                self.split.set_show_sidebar(false);
            }
        }
        if redraw.follow {
            let mailbox = self.shown();
            self.list
                .set_show_accounts(mailbox.account().is_none() && self.mail_accounts().len() > 1);
            self.list.set_show_folders(mailbox.shows_folders());
            let accounts = self.accounts_of(&mailbox);
            self.word_buttons(&self.conversation, &mailbox, accounts);
            self.gate(&self.scene());
            self.follow_categories();
            self.follow_follow_ups();
        }
        if redraw.category {
            let category = self.listing.category();
            self.categories.show_names(category);
            self.focus.show_names(category);
        }
    }

    fn search(self: &Rc<Self>, query: String) {
        self.leave_files();
        self.listing.search(query);
    }

    // ---- Opening threads -------------------------------------------------

    fn addresses_for(&self, account_id: AccountId) -> Vec<String> {
        self.account(account_id)
            .map(|a| vec![a.email])
            .unwrap_or_default()
    }

    /// Every address of every account, the ones they send as among them.
    fn every_address(&self) -> Vec<String> {
        let Some(app) = self.app.upgrade() else {
            return Vec::new();
        };
        let settings = app.settings();
        app.accounts()
            .iter()
            // The account's own address is among them.
            .flat_map(|account| settings.senders(&account.email))
            .map(|sender| sender.email)
            .collect()
    }

    /// Whether the person gets mail at more than one address: across the
    /// mail accounts, their own addresses and the ones they send as.
    fn several_addresses(&self) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        let settings = app.settings();
        let addresses: Vec<String> = mailrs_domain::sending_accounts(&app.accounts())
            .iter()
            .flat_map(|account| settings.senders(&account.email))
            .map(|sender| sender.email)
            .collect();
        mailrs_client::render::several_addresses(addresses.iter().map(String::as_str))
    }

    fn open_thread(self: &Rc<Self>, summary: ThreadSummary) {
        self.nav.set_show_content(true);
        self.follow_sender_actions(summary.account_id);
        if self.conversation.is_showing_row(&summary) {
            // Coming back before another one loaded: drop that one, or the
            // next key would reach it.
            self.conversation.stop_loading_another();
            return;
        }
        self.load_into(Rc::clone(&self.conversation), summary);
        self.refresh_task_strips();
    }

    // ---- Actions on the selection or the open conversation -----------------

    fn picked(self: &Rc<Self>, picked: Picked) {
        // The rows picked are what the Labels button reaches next, before
        // the conversation they open has loaded.
        let accounts: Vec<AccountId> = match &picked {
            Picked::One(row) => vec![row.account_id],
            Picked::Many(rows) => rows.iter().map(|r| r.account_id).collect(),
            Picked::None => Vec::new(),
        };
        let shown = self.shown();
        let reached = match accounts.is_empty() {
            true => self.accounts_of(&shown),
            false => accounts.clone(),
        };
        let mut scene = self.scene();
        scene.reached = reached.iter().map(|id| (*id, self.offers(*id))).collect();
        self.word_buttons(&self.conversation, &shown, reached);
        self.word_filing(&self.conversation, accounts);
        self.gate(&scene);
        match picked {
            // A queued message has no Gmail thread; the thread run shows
            // it from what the outbox kept.
            Picked::One(row) => self.open_thread(Rc::unwrap_or_clone(row)),
            Picked::Many(rows) => {
                let threading = self.settings_with(|s| s.threading);
                let summaries: Vec<mailrs_domain::ThreadSummary> =
                    rows.iter().map(|row| (**row).clone()).collect();
                self.conversation
                    .show_many(&mailrs_client::listing::selected::many(
                        &summaries, threading,
                    ));
            }
            Picked::None => self.conversation.leave(),
        }
    }

    /// Updates the bulk page after the list changed under a multiple selection.
    fn follow_selection(self: &Rc<Self>) {
        match self.list.picked() {
            Picked::Many(rows) => self.picked(Picked::Many(rows)),
            picked if self.conversation.showing_many() => self.picked(picked),
            _ => {}
        }
    }

    /// The one table over [`Action`]: what a conversation's buttons, menus
    /// and keys do, whether the conversation is in the main window or in a
    /// window of its own. `view` says what the action applies to.
    pub(super) fn act(self: &Rc<Self>, view: &Rc<ConversationView>, action: Action) {
        match action {
            Action::Invitation(action) => self.invitation_action(view, action),
            Action::Summarize => self.analyze(view, mailrs_client::assistant::Analysis::Summarize),
            Action::Explain => self.analyze(view, mailrs_client::assistant::Analysis::Explain),
            Action::Receipt { message_id, send } => self.answer_receipt(view, message_id, send),
            Action::KnowSender { message_id, known } => self.know_sender(view, message_id, known),
            Action::MoveToJunk => self.press(view, Press::Label(TriageAction::Junk)),
            Action::Card(act) => self.card_action(view, act),
            Action::Reply(kind) => self.reply(view, kind),
            Action::EditDraft => self.edit_draft_from(view),
            Action::Archive
            | Action::Trash
            | Action::Junk
            | Action::ToggleStar
            | Action::ToggleRead
            | Action::MarkRead
            | Action::MarkUnread => {
                if let Some(button) = press::Button::of(&action) {
                    self.press(view, Press::Button(button));
                }
            }
            Action::Unsubscribe => self.unsubscribe(Rc::clone(view)),
            Action::HideListNotice => {
                if let (Some(email), Some(app)) =
                    (view.find(OpenThread::list_sender), self.app.upgrade())
                {
                    app.change_settings(Change::HideListNotice { email });
                }
            }
            Action::LoadImages => self.load_images_once(view),
            Action::Unfolded => self.count_pictures(view),
            Action::SaveAttachment { message_id, index } => {
                self.save_attachment_from(view, message_id, index)
            }
            Action::PreviewAttachment { message_id, index } => {
                self.preview_attachment_from(view, message_id, index)
            }
            Action::SaveAllAttachments { message_id } => {
                self.save_all_attachments_from(view, message_id)
            }
            Action::ViewSource { message_id } => self.view_source_of(view, Some(message_id)),
            Action::Mailto(rest) => {
                if let Some(app) = self.app.upgrade() {
                    let mailto = mailrs_client::compose::parse_mailto(&rest);
                    app.new_mailto(self.account_in_view(), mailto);
                }
            }
            Action::ShowContact(address) => self.show_contact_from(view, address),
            Action::MessageMenu { message_id, x, y } => {
                self.open_message_menu(view, &message_id, x, y)
            }
            Action::LinkMenu {
                message_id,
                href,
                x,
                y,
            } => self.open_link_menu(view, &message_id, &href, x, y),
            Action::OpenLink(href) => self.open_link(view, &href),
            Action::Translate => self.translate_message(view),
            Action::NeverTranslate(language) => self.never_translate(language),
        }
    }

    /// Opens the card for one sender: what the address book knows, or the
    /// message header alone when the address book has never heard of them.
    fn show_contact_from(self: &Rc<Self>, view: &ConversationView, address: String) {
        if address.trim().is_empty() {
            return;
        }
        let name = view.find(|open| {
            open.messages
                .iter()
                .filter_map(|m| m.from.clone())
                .find(|a| a.email.eq_ignore_ascii_case(&address))
                .map(|a| a.display().to_string())
        });
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let book = this.core.contacts();
            let looked_up = {
                let (book, address) = (book, address.clone());
                this.core
                    .call(async move { book.card(&address).await })
                    .await
            };
            let card = looked_up.unwrap_or_else(|err| {
                tracing::warn!(error = %err, "could not read the contact");
                None
            });
            let Some(app) = this.app.upgrade() else {
                return;
            };
            let vip = app.settings_with(|s| s.is_vip(&address));
            let card = mailrs_client::contacts::card::card(
                card,
                &address,
                name.as_deref(),
                vip,
                app.photo(&address),
            );
            let person = contact_card::Person {
                name: card.name.clone(),
                email: card.email.clone(),
                addresses: card.addresses.iter().map(|a| a.address.clone()).collect(),
                organization: card.organization.clone(),
                phone: card.phone.clone(),
                photo: card
                    .face
                    .file
                    .as_ref()
                    .map(|file| app.core.contacts().photo_dir().join(file)),
                vip,
            };
            let display = person.name.clone();
            let all_mail = card.all_mail.clone();
            let window = Rc::clone(&this);
            contact_card::present(&this.window, person, move |choice| match choice {
                contact_card::Choice::Write(to) => {
                    window.act(&window.conversation, Action::Mailto(to))
                }
                contact_card::Choice::ToggleVip => {
                    let Some(app) = window.app.upgrade() else {
                        return;
                    };
                    app.change_settings(Change::ToggleVip {
                        email: address.clone(),
                        name: display.clone(),
                    });
                    let added = app.settings_with(|s| s.is_vip(&address));
                    window.toast(&vip_message(added, &display));
                }
                contact_card::Choice::AllMail => {
                    window.search(all_mail.clone());
                }
            });
        });
    }

    /// Whether the window holds something the person has not finished:
    /// a dialog is up, such as the editor of an event, a rule or a
    /// signature, or a task's text is open in its pane.
    pub fn unfinished(&self) -> bool {
        self.window.visible_dialog().is_some() || self.tasks.text_open()
    }

    /// The window a question about `view` comes up over: the one the view
    /// is in, which for a conversation in a window of its own is not the
    /// main one.
    pub(in crate::ui::window) fn parent_of(&self, view: &ConversationView) -> gtk::Window {
        view.window()
            .unwrap_or_else(|| self.window.clone().upcast())
    }

    /// The account the reader is looking at: the open conversation's, else
    /// the mailbox's. A new message comes from it unless Preferences names
    /// another.
    fn account_in_view(&self) -> Option<AccountId> {
        self.conversation
            .read(|o| o.account_id)
            .or_else(|| self.shown().account())
    }

    /// Carries out what `press` comes to on what `view` reaches.
    pub(in crate::ui::window) fn press(self: &Rc<Self>, view: &Rc<ConversationView>, press: Press) {
        let reach = self.reach(view);
        self.press_on(view, reach, press::Scope::Shown, press);
    }

    /// Carries out what `press` comes to on `reach`, made in `view`, and
    /// says whether it does anything. Everything but a question before
    /// erasing happens before this returns, so the next row is open by
    /// the time the press's handler is done.
    pub(in crate::ui::window) fn press_on(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        reach: Reach,
        scope: press::Scope,
        press: Press,
    ) -> bool {
        let mailbox = reach.mailbox.clone();
        let accounts = press::reached(&reach.targets, |id| self.account(id), |id| self.offers(id));
        // A drop onto another account's mailbox needs that account's
        // server to take a copy of a message it never received.
        let lands = match &press {
            press::Press::Drop(to) => to.account().is_some_and(|id| self.offers(id).lands_mail),
            _ => false,
        };
        let plan = press::plan(Pressed {
            press,
            reach,
            scope,
            flag_color: self.settings_with(|s| s.flag_color),
            threaded: self.settings_with(|s| s.threading),
            accounts,
            lands,
        });
        let taken = plan.taken();
        let pressing = Pressing {
            mailbox,
            window: Rc::clone(self),
            view: Rc::clone(view),
        };
        let mut run = Box::pin(async move { press::carry_out(plan, &pressing).await });
        if (&mut run).now_or_never().is_none() {
            glib::spawn_future_local(run);
        }
        taken
    }

    /// Adds or removes a label from the label list, or moves into a
    /// folder from it. `follow` is the conversation the list was opened
    /// over; a list opened over one message passes none, and the reader
    /// stays where they are.
    fn press_label(
        self: &Rc<Self>,
        targets: Vec<Target>,
        press: Press,
        follow: Option<&Rc<ConversationView>>,
    ) {
        let view = follow.map_or_else(|| Rc::clone(&self.conversation), Rc::clone);
        let reach = Reach {
            targets,
            marks: Default::default(),
            muted: false,
            mailbox: self.mailbox_of(&view),
        };
        let scope = match follow {
            Some(_) => press::Scope::Shown,
            None => press::Scope::Carried { open: false },
        };
        self.press_on(&view, reach, scope, press);
    }

    /// Mutes the targets, or unmutes them when they are muted already.
    /// Gmail archives the replies to a muted thread with its own filters,
    /// so muting here is the label and one archive.
    fn toggle_mute(self: &Rc<Self>) {
        let view = Rc::clone(&self.conversation);
        self.press(&view, Press::Mute);
    }

    /// Words the trash button of `view` for `mailbox`: the folder's own
    /// words, or what Delete calls off in a mailbox of queued mail. In a
    /// Trash the button shows while any account in `accounts`, the ones an
    /// action on `view` reaches, can delete mail for good.
    pub(super) fn word_buttons(
        &self,
        view: &ConversationView,
        mailbox: &Mailbox,
        accounts: impl IntoIterator<Item = AccountId>,
    ) {
        let erases = self.erases(accounts);
        view.set_folder(mailbox.folder(), erases);
        if let Some((word, tip)) = press::trash_words(mailbox) {
            view.set_trash_words(&word, &tip);
        }
    }

    /// The accounts whose mail `mailbox` lists: its own, or every account
    /// for a mailbox that spans them.
    fn accounts_of(&self, mailbox: &Mailbox) -> Vec<AccountId> {
        match mailbox.account() {
            Some(id) => vec![id],
            None => self.mail_accounts().iter().map(|a| a.id).collect(),
        }
    }

    /// Whether the server of any account in `accounts` can delete mail for
    /// good. Delete Forever then erases the mail of the accounts that can,
    /// and its question names the others.
    fn erases(&self, accounts: impl IntoIterator<Item = AccountId>) -> bool {
        accounts
            .into_iter()
            .any(|id| self.offers(id).delete_forever)
    }

    /// Erases the targets. Nothing reverses this, so the toast offers no
    /// Undo, and a missing permission leaves every row where it is.
    fn delete_forever(self: &Rc<Self>, view: &Rc<ConversationView>, targets: Vec<Target>) {
        let account_id = targets[0].account_id;
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let actions = this.core.actions();
            let erased = this
                .core
                .call(async move { actions.erase(&targets).await })
                .await;
            let outcome = match erased {
                Ok(Permitted::Done(outcome)) => outcome,
                Ok(Permitted::NeedsPermission) => {
                    return this.ask_permission(account_id, Permission::Delete, Occasion::Needed);
                }
                Err(err) => {
                    return this.failed(&gettext("Could not delete the mail: {reason}"), &err);
                }
            };
            this.after_mail(Cause::Erased, &outcome, Some(&*view));
            if let Some(error) = outcome.first_error() {
                return this.toast(error);
            }
            this.toast(&deleted_forever_message(
                outcome.done.len(),
                this.settings_with(|s| s.threading),
            ));
        });
    }

    /// Reloads the photos every open conversation shows and draws each again.
    fn reopen_for_photos(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        for view in self.views() {
            let found = view.read(|open| (open.senders(), open.checked_senders.clone()));
            if let Some((senders, checked)) = found {
                view.set_photos(
                    app.sender_photos(senders.into_iter().filter(|s| !s.is_empty()), &checked),
                );
            }
        }
    }

    /// Explains what `permission` adds for the account and offers to ask
    /// the provider for it. Every `Permitted::NeedsPermission` answer the window
    /// or the assistant gets comes here; `occasion` decides whether the
    /// question comes each time or once a run.
    pub fn ask_permission(
        self: &Rc<Self>,
        account_id: AccountId,
        permission: Permission,
        occasion: Occasion,
    ) {
        let Some(account) = self.account(account_id) else {
            return;
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let email = &account.email;
            if permission::ask(
                &this.window,
                account_id,
                email,
                account.provider,
                permission,
                occasion,
            )
            .await
            {
                this.grant(account.email);
            }
        });
    }

    /// Sends `email` through its provider's consent again, once the person
    /// has chosen Grant Access. Each consent asks for every scope Penguin
    /// Mail uses, so this is the one path a permission or the banner
    /// needs. An IMAP or POP3 account has no consent to run.
    fn grant(self: &Rc<Self>, email: String) {
        // The consent belongs to the Google account when a mail account of
        // another provider holds the same address.
        let account = self
            .accounts()
            .into_iter()
            .filter(|account| account.email.eq_ignore_ascii_case(&email))
            .max_by_key(|account| account.provider == mailrs_domain::Provider::Gmail);
        match account {
            Some(account) => {
                if let Some(browser) = Browser::of(account.provider) {
                    self.sign_in_in_browser(browser, Some(email));
                }
            }
            // An address no account has yet goes to Google, as before.
            None => self.sign_in_in_browser(Browser::Google, Some(email)),
        }
    }

    /// [`MainWindow::grant`] for an account known only by its id: the one
    /// path the Grant Access banner, the calendar sidebar row and the
    /// Preferences rows all end at.
    pub fn grant_access(self: &Rc<Self>, account_id: AccountId) {
        if let Some(account) = self.account(account_id) {
            use mailrs_client::preferences::account::{Grant, grant};
            let route = self.route_of(account_id);
            if grant(route) == Grant::ConnectCalendar {
                return self.connect_calendar(account);
            }
            self.grant(account.email);
        }
    }

    /// Offers `account` its Google calendar and contacts.
    fn connect_calendar(self: &Rc<Self>, account: Account) {
        self.present_add_account(Opening::Consent(account));
    }

    /// Says an API is switched off in the Google Cloud project Penguin Mail
    /// signs in with. No permission fixes that, so this offers the page in
    /// Google Cloud that turns it on.
    pub(super) fn explain_api_off(self: &Rc<Self>, service: &str, enable_url: &str) {
        let question = confirm(
            &fill(&gettext("Turn On the {service}"), &[("service", service)]),
            &mailrs_client::own_project::api_off_body(service),
            &gettext("Open Google Cloud"),
            Tone::Suggested,
        )
        .not_now();
        let this = Rc::clone(self);
        let url = enable_url.to_string();
        glib::spawn_future_local(async move {
            if question.ask(&this.window).await {
                gtk::UriLauncher::new(&url).launch(
                    Some(&this.window),
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
        });
    }

    /// Draws the rows and open conversations again once the contact photos
    /// on disk are known, so they show faces instead of initials.
    fn contacts_loaded(self: &Rc<Self>) {
        // Contacts tells the calendar itself when a birthday changed.
        self.contacts.reload();
        self.list.photos_changed();
        self.reopen_for_photos();
    }

    /// Runs `action` on the targets, as mail picked from no one place. See
    /// [`Self::perform_from`].
    fn perform(
        self: &Rc<Self>,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        message: Option<String>,
    ) {
        self.perform_from(targets, action, history, message, MovedFrom::nowhere());
    }

    /// Runs `action` on the targets, picked from `from`. With
    /// `History::Record`, the toast says what changed, `message` in place
    /// of the usual text, and offers Undo.
    fn perform_from(
        self: &Rc<Self>,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        message: Option<String>,
        from: MovedFrom,
    ) {
        if targets.is_empty() {
            return;
        }
        // The rows leave and the toast shows now; the server may take a
        // while, behind a sync pass or a slow connection.
        let asked = targets.len();
        let reading =
            if history == History::Skip && action == MailAction::Triage(TriageAction::MarkRead) {
                targets
                    .iter()
                    .cloned()
                    .map(|target| self.list.begin_read(target))
                    .collect()
            } else {
                Vec::new()
            };
        let stays = keeps_imported(&action)
            && targets.iter().all(|t| {
                self.account(t.account_id)
                    .is_some_and(|a| a.provider == Provider::Local)
            });
        let leaving = (leaves(&action, &self.shown()) && !stays).then(|| {
            self.list
                .retain(|row| !targets.iter().any(|target| covers(target, row)));
            self.follow_selection();
            self.in_flight.leave(&targets)
        });
        let run = match history {
            History::Record => Some(self.announce(&action, asked, message)),
            History::Skip => None,
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let outcome = this.core.act(targets, action.clone(), history, from).await;
            for mark in reading {
                let read = outcome.done.contains(&mark.target);
                this.list.end_read(&mark, read);
                if read && this.lists_unread_only() {
                    this.list.keep_read(&mark);
                }
            }
            if let Some(leaving) = leaving {
                this.in_flight.arrived(leaving);
            }
            this.after_mail(Cause::Did(&action, history), &outcome, None);
            if let Some(run) = &run {
                this.ran(run, &outcome);
            }
            // What the action did not change lists again where it was.
            if some_stayed(leaving.is_some(), asked, &outcome) {
                this.listing.everything();
            }
            if let Some(error) = outcome.first_error() {
                this.say_now(error);
            }
        });
    }

    /// Reverses the organizing action on top of the undo stack, whether
    /// the window or the assistant took it. The one before it is left for
    /// the next press.
    fn undo(self: &Rc<Self>) {
        // An action still on its way is not on the stack yet, and pressing
        // Undo right after it means that one.
        if self.undo_newest() {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let undone = this.core.undo().await;
            if let Some(undone) = &undone {
                this.after_mail(Cause::Undid, &undone.outcome, None);
            }
            this.say_undone(undone);
        });
    }

    /// The label list for what the Labels button reaches: the selection,
    /// or the open conversation.
    fn label_popover(self: &Rc<Self>) -> gtk::Popover {
        let view = Rc::clone(&self.conversation);
        let targets = self.reach(&view).targets;
        let applied: HashSet<String> = match targets.len() {
            1 => view
                .read(|o| {
                    o.messages
                        .iter()
                        .flat_map(|m| m.held.mailboxes.clone())
                        .collect()
                })
                .unwrap_or_default(),
            _ => HashSet::new(),
        };
        let from = self.mailbox_of(&view);
        self.label_popover_for(targets, applied, Some(view), from)
    }

    /// Labels of the targets' account, with `applied` already ticked. Mail
    /// from several accounts gets every label name those accounts hold.
    /// `follow` is the conversation to move on from when a label change
    /// takes its mail out of the mailbox on screen.
    pub(super) fn label_popover_for(
        self: &Rc<Self>,
        targets: Vec<Target>,
        applied: HashSet<String>,
        follow: Option<Rc<ConversationView>>,
        from: Mailbox,
    ) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let moving = self.moving_pick.take();
        let accounts: HashSet<AccountId> = targets.iter().map(|t| t.account_id).collect();
        let message = |text: &str| {
            gtk::Label::builder()
                .label(text)
                .wrap(true)
                .max_width_chars(28)
                .margin_top(12)
                .margin_bottom(12)
                .margin_start(12)
                .margin_end(12)
                .build()
        };
        if targets.is_empty() {
            let shown = self.accounts_of(&self.shown());
            let filing = Filing::of(shown.into_iter().map(|id| self.offers(id)));
            popover.set_child(Some(&message(&filing.nothing_picked())));
            return popover;
        }
        let Some(&account_id) = accounts.iter().next().filter(|_| accounts.len() == 1) else {
            // Mail from several accounts takes labels by name, since each
            // account has its own label behind a name.
            let filing = Filing::across(accounts.iter().map(|id| self.offers(*id)));
            let list = match filing {
                Filing::Labels => self.labels_by_name(&accounts, &popover),
                Filing::Folders => None,
            };
            match list {
                Some(list) => popover.set_child(Some(&list)),
                None => popover.set_child(Some(&message(&filing.one_account_only()))),
            }
            return popover;
        };
        let filing = Filing::of([self.offers(account_id)]);
        let mut labels: Vec<Label> = self
            .labels_of(account_id)
            .into_iter()
            .filter(|l| match filing {
                Filing::Labels => l.kind == mailrs_domain::LabelKind::User,
                Filing::Folders => {
                    matches!(
                        l.kind,
                        mailrs_domain::LabelKind::User | mailrs_domain::LabelKind::System
                    ) && l.role != Some(mailrs_domain::Role::Inbox)
                }
            })
            .collect();
        labels.sort_by_key(|l| l.name.to_lowercase());
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let inbox = gtk::Button::builder()
            .label(gettext("Move to Inbox"))
            .css_classes(["flat"])
            .build();
        crate::ui::name(&inbox, &gettext("Move to Inbox"));
        let into_inbox = mailrs_client::moving::move_action(
            &from,
            &Mailbox::Standard {
                account_id,
                which: crate::ui::Standard::Inbox,
            },
        )
        .ok();
        inbox.set_sensitive(into_inbox.is_some());
        let (weak, pop) = (Rc::downgrade(self), popover.clone());
        {
            let (targets, follow) = (targets.clone(), follow.clone());
            inbox.connect_clicked(move |_| {
                pop.popdown();
                if let (Some(win), Some(triage)) = (weak.upgrade(), into_inbox.as_ref()) {
                    win.press_label(
                        targets.clone(),
                        Press::Label(triage.clone()),
                        follow.as_ref(),
                    );
                }
            });
        }
        content.append(&inbox);
        // A message sits in one folder, so no folder shows as ticked.
        let applied = match filing {
            Filing::Labels => applied,
            Filing::Folders => HashSet::new(),
        };
        let create = gtk::Button::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("list-add-symbolic")
                    .label(filing.new_item())
                    .build(),
            )
            .css_classes(["flat"])
            .margin_top(4)
            .build();
        let pick = move |id: &str, name: &str, applied: bool| match moving {
            true => move_choice(filing, account_id, id, name, applied),
            false => filing_choice(filing, id, name, applied),
        };
        let (weak, pop) = (Rc::downgrade(self), popover.clone());
        {
            let (targets, follow) = (targets.clone(), follow.clone());
            create.connect_clicked(move |_| {
                pop.popdown();
                if let Some(win) = weak.upgrade() {
                    let (targets, follow) = (targets.clone(), follow.clone());
                    win.new_label(
                        account_id,
                        Some(Box::new(move |win, label| {
                            win.press_label(
                                targets.clone(),
                                pick(&label.id, &shown_name(&label.name), false),
                                follow.as_ref(),
                            )
                        })),
                    );
                }
            });
        }
        if labels.is_empty() {
            content.append(&message(&filing.none_yet()));
            content.append(&create);
            popover.set_child(Some(&content));
            return popover;
        }
        let list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        let source = from
            .moved_from()
            .of(account_id)
            .cloned()
            .or_else(|| match from.folder() {
                Some(mailrs_domain::Folder::Archive) => {
                    Some(mailrs_domain::MailSet::Role(Role::Archive))
                }
                Some(mailrs_domain::Folder::AllMail) => {
                    Some(mailrs_domain::MailSet::Role(Role::All))
                }
                _ => None,
            });
        let applied = Rc::new(applied);
        let row_of = {
            let applied = Rc::clone(&applied);
            move |label: &Label| {
                let row = gtk::Box::builder().spacing(10).build();
                let check = gtk::Image::from_icon_name("object-select-symbolic");
                check.set_opacity(if applied.contains(&label.id) {
                    1.0
                } else {
                    0.0
                });
                row.append(&check);
                row.append(
                    &gtk::Label::builder()
                        .label(shown_name(&label.name))
                        .xalign(0.0)
                        .build(),
                );
                let row = gtk::ListBoxRow::builder()
                    .child(&row)
                    .activatable(true)
                    .build();
                if filing == Filing::Folders
                    && source.as_ref().is_some_and(|source| match source {
                        mailrs_domain::MailSet::Mailbox(id) => *id == label.id,
                        mailrs_domain::MailSet::Role(role) => label.role == Some(*role),
                        _ => false,
                    })
                {
                    row.set_sensitive(false);
                }
                // The tick beside the name is drawn at zero opacity when the
                // label is off, which says nothing out loud.
                crate::ui::name(
                    &row,
                    &label_row_name(&label.name, mark(applied.contains(&label.id))),
                );
                row
            }
        };
        // The sidebar's hidden folders, such as IMAP folders nobody
        // subscribes to, stay out of the list until a search names them.
        let hidden = self
            .app
            .upgrade()
            .map(|app| app.hidden_labels(account_id))
            .unwrap_or_default();
        let searchable = !hidden.is_empty();
        let labels = Rc::new(labels);
        let rows: Rc<RefCell<Vec<Label>>> = Rc::default();
        let fill = {
            let (list, labels, rows) = (list.clone(), Rc::clone(&labels), Rc::clone(&rows));
            move |query: &str| {
                list.remove_all();
                let found: Vec<Label> = organize::picked(&labels, &hidden, query)
                    .into_iter()
                    .cloned()
                    .collect();
                for label in &found {
                    list.append(&row_of(label));
                }
                *rows.borrow_mut() = found;
            }
        };
        fill("");
        let (weak, pop) = (Rc::downgrade(self), popover.clone());
        list.connect_row_activated(move |_, row| {
            let Some(win) = weak.upgrade() else { return };
            let Some(label) = rows.borrow().get(row.index() as usize).cloned() else {
                return;
            };
            pop.popdown();
            win.press_label(
                targets.clone(),
                pick(
                    &label.id,
                    &shown_name(&label.name),
                    applied.contains(&label.id),
                ),
                follow.as_ref(),
            );
        });
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(360)
            .min_content_width(220)
            .build();
        let placeholder = match searchable {
            true => gettext("Search all folders"),
            false => filing.find(),
        };
        let (search, none) = organize::picker_search(
            &placeholder,
            &filing.no_match(),
            &popover,
            &list,
            &scroller,
            fill,
        );
        content.append(&search);
        content.append(&scroller);
        content.append(&none);
        content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        content.append(&create);
        popover.set_child(Some(&content));
        popover
    }

    /// The tag list for what the Tags button reaches: the selection, or
    /// the open conversation.
    fn tag_popover(self: &Rc<Self>) -> gtk::Popover {
        let view = Rc::clone(&self.conversation);
        let targets = self.reach(&view).targets;
        let applied: HashSet<String> = match targets.len() {
            1 => view
                .read(|o| {
                    o.messages
                        .iter()
                        .flat_map(|m| m.held.mailboxes.clone())
                        .collect()
                })
                .unwrap_or_default(),
            _ => HashSet::new(),
        };
        self.tag_popover_for(targets, applied, Some(view))
    }

    /// The tags of the targets' account, with `applied` already ticked. A
    /// tag is added or taken off, never moved to, and none is made here:
    /// Outlook makes them. `follow` is the conversation to move on from
    /// when a change takes its mail out of the mailbox on screen.
    pub(super) fn tag_popover_for(
        self: &Rc<Self>,
        targets: Vec<Target>,
        applied: HashSet<String>,
        follow: Option<Rc<ConversationView>>,
    ) -> gtk::Popover {
        let popover = gtk::Popover::new();
        let accounts: Vec<AccountId> = targets.iter().map(|t| t.account_id).collect();
        // `applied` is known for one conversation alone; for more it is
        // empty and every tag shows off.
        let carried: HashMap<String, usize> = applied.into_iter().map(|id| (id, 1)).collect();
        let picker = mailrs_client::filing::picker::tags(
            &accounts,
            targets.len(),
            &|id| self.labels_of(id),
            &carried,
        );
        if let Some(text) = &picker.message {
            popover.set_child(Some(
                &gtk::Label::builder()
                    .label(text)
                    .wrap(true)
                    .max_width_chars(28)
                    .margin_top(12)
                    .margin_bottom(12)
                    .margin_start(12)
                    .margin_end(12)
                    .build(),
            ));
            return popover;
        }
        let tags = picker.find("");
        let list = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar"])
            .selection_mode(gtk::SelectionMode::None)
            .build();
        for tag in &tags {
            let row = gtk::Box::builder().spacing(10).build();
            // The tick keeps its place at zero opacity when the tag is off,
            // so the dot and the name start at the same x on every row.
            let check = gtk::Image::from_icon_name("object-select-symbolic");
            check.set_opacity(if tag.mark == Mark::On { 1.0 } else { 0.0 });
            row.append(&check);
            row.append(&super::sidebar::tag_dot(tag.color.as_deref()));
            row.append(&gtk::Label::builder().label(&tag.name).xalign(0.0).build());
            let row = gtk::ListBoxRow::builder()
                .child(&row)
                .activatable(true)
                .build();
            // The tick is drawn at zero opacity when the tag is off, which
            // says nothing out loud.
            crate::ui::name(&row, &tag.spoken);
            list.append(&row);
        }
        let (weak, pop) = (Rc::downgrade(self), popover.clone());
        list.connect_row_activated(move |_, row| {
            let (Some(win), Some(tag)) = (weak.upgrade(), tags.get(row.index() as usize)) else {
                return;
            };
            pop.popdown();
            win.press_label(
                targets.clone(),
                filing_choice(Filing::Labels, &tag.id, &tag.name, tag.mark == Mark::On),
                follow.as_ref(),
            );
        });
        let scroller = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(360)
            .min_content_width(220)
            .build();
        popover.set_child(Some(&scroller));
        popover
    }

    fn change_text_size(self: &Rc<Self>, step: i32) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.change_settings(Change::StepTextSize(step));
    }

    /// Opens the mailbox at `position` in the sidebar, counting from 1.
    fn go_to_mailbox(self: &Rc<Self>, position: usize) {
        let Some(mailbox) = self
            .sidebar
            .shown_mailboxes()
            .get(position.saturating_sub(1))
            .cloned()
        else {
            return;
        };
        // Before the line is picked, which the page would take back.
        self.leave_files();
        self.sidebar.select(&mailbox);
        self.show_mailbox(mailbox);
    }

    /// Opens the mailbox a key sequence names: "inbox", "flagged",
    /// "drafts", "sent" or "all-mail".
    fn go_to_named(self: &Rc<Self>, name: &str) {
        use crate::ui::Standard;
        let wanted = match name {
            "inbox" => Mailbox::Unified(Standard::Inbox),
            "flagged" => Mailbox::Unified(Standard::Flagged),
            "drafts" => Mailbox::Unified(Standard::Drafts),
            "sent" => Mailbox::Unified(Standard::Sent),
            "all-mail" => Mailbox::Folder {
                account_id: None,
                folder: mailrs_domain::Folder::AllMail,
            },
            _ => return,
        };
        if let Some(position) = self.sidebar.mailboxes().iter().position(|m| *m == wanted) {
            self.go_to_mailbox(position + 1);
        }
    }

    /// The `o` key: opens the conversation in focus, or the selected one,
    /// and shows it where the list and the conversation stack.
    fn open_focused(&self) {
        if self.list.open_focused() {
            self.nav.set_show_content(true);
        }
    }

    /// Replies to or forwards the newest message in `view`.
    pub(super) fn reply(self: &Rc<Self>, view: &Rc<ConversationView>, kind: ReplyKind) {
        self.reply_to(view, kind, None)
    }

    /// Replies to or forwards one message of `view`, or its newest one
    /// when `only` names none.
    pub(super) fn reply_to(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        kind: ReplyKind,
        only: Option<&str>,
    ) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        // A loose message opened with no account has nowhere to go out from.
        if view.read(|open| open.loose.as_ref().is_some_and(|l| !l.has_account)) == Some(true) {
            return self.toast(&gettext("Add an account to reply or forward"));
        }
        // A forward of a body that has not come would send the preview line
        // and none of the files, and a reply would quote the same line.
        match view.read(|open| open.body_state(only)).flatten() {
            None => return,
            Some(BodyState::Loading) => return self.answer_when_loaded(view, kind, only),
            Some(BodyState::Failed) if kind == ReplyKind::Forward => {
                return self.toast(&compose::forwarding::not_loaded());
            }
            Some(_) => {}
        }
        // Imported mail is answered from a real account, when there is one.
        if app.default_account(None).is_none() {
            return self.toast(&gettext("Add an account to reply or forward"));
        }
        let Some(answering) = view.find(|open| open.answering(only, kind == ReplyKind::Forward))
        else {
            return;
        };
        self.answer(&app, view, kind, answering, None);
    }

    /// Opens the composer on a reply to or a forward of the message in
    /// `answering`, with `words` already written when there are any. `view`
    /// holds the files a forward takes from the screen.
    pub(super) fn answer(
        self: &Rc<Self>,
        app: &Rc<App>,
        view: &Rc<ConversationView>,
        kind: ReplyKind,
        answering: mailrs_client::open_thread::Answering,
        words: Option<&str>,
    ) {
        let app = Rc::clone(app);
        let mut draft = app.outgoing(|outgoing| outgoing.answer(kind, &answering));
        if let Some(words) = words {
            draft.begin_with(words);
        }
        if answering.attachments.is_empty() {
            app.open_composer(draft, Signature::Add);
            return;
        }
        let held = view
            .find(|open| open.opened_files.get(&answering.target.id).cloned())
            .unwrap_or_default();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let files = compose::forwarding::files(&this.core, &answering, held).await;
            draft.attachments.extend(files.attachments);
            for line in files.missing {
                this.toast(&line);
            }
            app.open_composer(draft, Signature::Add);
        });
    }

    /// Waits for the body of the message to answer, then answers it. A reader
    /// who opens another conversation meanwhile gets nothing.
    fn answer_when_loaded(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        kind: ReplyKind,
        only: Option<&str>,
    ) {
        let Some(target) = view.read(OpenThread::target) else {
            return;
        };
        if self.answer_waits.replace(true) {
            return;
        }
        if kind == ReplyKind::Forward {
            self.toast(&compose::forwarding::loading());
        }
        let (this, view, only) = (Rc::clone(self), Rc::clone(view), only.map(str::to_string));
        glib::spawn_future_local(async move {
            while view.is_showing(&target)
                && view.read(|open| open.body_state(only.as_deref()))
                    == Some(Some(BodyState::Loading))
            {
                glib::timeout_future(reveal::REVEAL_STEP).await;
            }
            this.answer_waits.set(false);
            if view.is_showing(&target) {
                this.reply_to(&view, kind, only.as_deref());
            }
        });
    }

    /// Opens the draft in `view` in the composer.
    pub(super) fn edit_draft_from(self: &Rc<Self>, view: &ConversationView) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let found = view.find(|open| {
            let draft = open
                .messages
                .iter()
                .rev()
                .find(|m| m.in_role(Role::Drafts))?
                .clone();
            Some((
                open.account_id,
                open.thread_id.clone(),
                open.messages.len() > 1,
                draft,
            ))
        });
        let Some((account_id, thread_id, in_thread, message)) = found else {
            return;
        };
        let claim = match app.editing.ask(editing::key(account_id, &message.id)) {
            Ask::Free(claim) => claim,
            Ask::Open(composer) => return composer.window().present(),
            Ask::Loading => return,
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let blank = app.blank_draft(account_id);
            let opened =
                mailrs_client::drafts::reopen(&this.core, blank, &thread_id, in_thread, &message)
                    .await;
            let opening = match opened {
                Ok(opening) => opening,
                Err(refused) => {
                    if refused.scheduled_changed {
                        this.scheduled_changed();
                    }
                    if !refused.words.is_empty() {
                        this.toast(&refused.words);
                    }
                    return;
                }
            };
            if opening.scheduled_changed {
                this.scheduled_changed();
            }
            let send_at = opening.draft.send_at;
            // The composer that saved it signed it then.
            let Some(composer) = app.open_composer(opening.draft, Signature::AsWritten) else {
                return;
            };
            claim.keep(&composer);
            // Closed as it opened, it goes back to the server for its hour,
            // so it still goes with the laptop shut.
            if let Some(id) = opening.reopened {
                // The app hands it back, since this window may be closed to
                // the tray by then.
                let app = Rc::downgrade(&app);
                composer.on_closed_unchanged(Box::new(move || {
                    if let Some(app) = app.upgrade() {
                        app.hold_unchanged(id);
                    }
                }));
            }
            if let Some(open_row) = opening.open_row {
                let open_row = Cell::new(Some(open_row));
                composer.on_destroy(Box::new(move || drop(open_row.take())));
                if let Some(at) = send_at
                    && opening.locked.is_none()
                {
                    composer.watch_hour(at);
                }
            }
            if let Some((notice, target)) = opening.locked {
                let cancel = target.map(|target| {
                    let weak = Rc::downgrade(&this);
                    Box::new(move || {
                        if let Some(win) = weak.upgrade() {
                            let view = Rc::clone(&win.conversation);
                            win.cancel_scheduled(&view, vec![target.clone()]);
                        }
                    }) as Box<dyn Fn()>
                });
                composer.lock(&notice, cancel);
            }
        });
    }

    // ---- Accounts ----------------------------------------------------------

    /// Adds a Google account, or signs in again the one at `expected`.
    fn authorize(self: &Rc<Self>, expected: Option<String>) {
        self.sign_in_in_browser(Browser::Google, expected);
    }

    /// Asks which kind of account to add, then adds it.
    pub(super) fn add_account(self: &Rc<Self>) {
        self.present_add_account(Opening::Pick);
    }

    fn present_add_account(self: &Rc<Self>, opening: Opening) {
        let weak = Rc::downgrade(self);
        super::add_account::present(&self.core, &self.window, opening, move |done| {
            let Some(win) = weak.upgrade() else { return };
            match done {
                Done::Added { account, name } => win.imap_added(&account, name),
                Done::BrowserAdded { account, name } => {
                    win.keep_send_as_name(&account, name);
                    if let Some(app) = win.app.upgrade() {
                        app.signed_in(&account);
                    }
                    win.refresh_accounts(Reload::Yes);
                }
                Done::OpenInbox(account_id) => {
                    let inbox = Mailbox::Standard {
                        account_id,
                        which: crate::ui::Standard::Inbox,
                    };
                    // The calendar shows when only calendar accounts were
                    // here before this one.
                    win.show_space(mailrs_client::settings::Space::Mail);
                    win.sidebar.select(&inbox);
                    win.show_mailbox(inbox);
                }
                Done::Grant(email) => win.grant(email),
                Done::CalendarConnected(account) => {
                    win.refresh_accounts(Reload::Yes);
                    if let Some(app) = win.app.upgrade() {
                        app.refresh_calendars();
                    }
                    win.calendar_connected(&account);
                }
                Done::CalendarAdded => win.calendar_added(),
                Done::SignedInAgain(account) => {
                    win.toast(&fill(
                        &gettext("{account} is signed in again."),
                        &[("account", &account.email)],
                    ));
                    // A calendar account has no mail for the list to read
                    // again.
                    win.refresh_accounts(if account.serves_mail() {
                        Reload::Yes
                    } else {
                        Reload::No
                    });
                    // A JMAP account may have signed in another way, through
                    // the browser or with an app password for its calendar,
                    // which changes the servers it can reach beside mail.
                    if account.provider == Provider::Jmap {
                        win.look_for_servers(&account);
                    }
                }
            }
        });
    }

    /// Import Mail, on the import under way if there is one.
    pub(super) fn import_mail(self: &Rc<Self>) {
        if self.import_open.replace(true) {
            return;
        }
        let (starts, adds, shows) = (
            Rc::downgrade(self),
            Rc::downgrade(self),
            Rc::downgrade(self),
        );
        let dialog = super::import_mail::present(
            &self.core,
            &self.window,
            super::import_mail::Hooks {
                start: Box::new(move |job| {
                    if let Some(win) = starts.upgrade() {
                        win.run_import(job);
                    }
                }),
                add_account: Box::new(move |address| {
                    if let Some(win) = adds.upgrade() {
                        win.present_add_account(Opening::Address(address));
                    }
                }),
                show_mail: Box::new(move || {
                    if let Some(win) = shows.upgrade() {
                        win.show_imported();
                    }
                }),
            },
        );
        let weak = Rc::downgrade(self);
        dialog.connect_closed(move |_| {
            if let Some(win) = weak.upgrade() {
                win.import_open.set(false);
            }
        });
    }

    /// Copies an import's mail into the place on this computer. It holds
    /// only the window weakly, and each batch is one write, so quitting
    /// leaves whole messages and a second run finishes.
    fn run_import(self: &Rc<Self>, job: Arc<Job>) {
        self.core.importing.replace(Some(Arc::clone(&job)));
        let core = Rc::clone(&self.core);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            core.run_import(Arc::clone(&job)).await;
            if let Some(win) = weak.upgrade() {
                win.refresh_accounts(Reload::Yes);
                // Removing the place ends the import and forgets it.
                let held = core.importing.borrow().is_some();
                if held && !win.import_open.get() {
                    win.toast(&gettext(
                        "The import has ended. Open Import Mail to see how it went.",
                    ));
                }
            }
        });
    }

    /// Shows the first imported folder, once the accounts are read.
    fn show_imported(self: &Rc<Self>) {
        self.refresh_accounts(Reload::No);
        let read = self.accounts_read.borrow().clone();
        let win = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Some(read) = read {
                read.await;
            }
            let Some(place) = win
                .mail_accounts()
                .into_iter()
                .find(|a| a.provider == Provider::Local)
            else {
                return;
            };
            let folder = win
                .labels_of(place.id)
                .into_iter()
                .filter(|label| label.kind == mailrs_domain::LabelKind::User)
                .min_by_key(|label| label.name.to_lowercase());
            let mailbox = match folder {
                Some(label) => Mailbox::Label {
                    account_id: place.id,
                    label_id: label.id,
                    name: label.name,
                },
                None => Mailbox::Folder {
                    account_id: Some(place.id),
                    folder: mailrs_domain::Folder::Archive,
                },
            };
            win.show_space(mailrs_client::settings::Space::Mail);
            win.sidebar.select(&mailbox);
            win.show_mailbox(mailbox);
        });
    }

    /// A calendar account signed in. The accounts are read again, and
    /// once they are the calendar shows and reads the new account's
    /// calendars, rather than leaving them to the next tick.
    fn calendar_added(self: &Rc<Self>) {
        self.refresh_accounts(Reload::No);
        let read = self.accounts_read.borrow().clone();
        let win = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Some(read) = read {
                read.await;
            }
            win.show_space(mailrs_client::settings::Space::Calendar);
            if let Some(app) = win.app.upgrade() {
                app.refresh_calendars();
            }
        });
    }

    /// Signs `account` in again the way it signed in first: its
    /// provider's page in the browser, step 2 of Another Provider with
    /// its servers, or the calendar page for a calendar account.
    /// Opens the dialog that types the address book beside a calendar
    /// account, with its own login if the server wants one.
    fn show_contacts_server(self: &Rc<Self>, account: Account) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let window = self.window.clone();
        glib::spawn_future_local(async move {
            let found = app
                .core
                .services_found(account.id)
                .await
                .unwrap_or_default();
            crate::ui::dav_edit::present(&app, &account, found, &window, || {});
        });
    }

    fn sign_in_again(self: &Rc<Self>, account: Account) {
        let sign_in = self
            .app
            .upgrade()
            .and_then(|app| app.google_sign_in(account.id));
        match mailrs_client::add_account::browser::again(&account, sign_in.as_ref(), &self.core) {
            Again::OnlineAccounts => {
                self.press_goa_banner(mailrs_client::goa_notice::Action::OpenOnlineAccounts);
            }
            Again::Browser(browser) => self.sign_in_in_browser(browser, Some(account.email)),
            Again::OwnProject { address } => self.present_add_account(Opening::OwnProject {
                start: OwnStart::Resume,
                address: Some(address),
            }),
            // The waiting page says why a build without a client cannot
            // sign in, before any page opens.
            Again::Refused(browser) => self.sign_in_in_browser(browser, Some(account.email)),
            Again::Form => self.present_add_account(Opening::Again(account)),
        }
    }

    /// An IMAP account signed in. The name the person typed is what their
    /// mail goes out under, kept as the account's one send-as address,
    /// since the server keeps no name.
    fn imap_added(self: &Rc<Self>, account: &Account, name: Option<String>) {
        self.keep_send_as_name(account, name);
        // The dialog stays open on the account's first sync, which says
        // what a toast would.
        self.refresh_accounts(Reload::Yes);
        // An Exchange account has no CalDAV or CardDAV server to look for.
        if account.provider != Provider::Ews {
            self.look_for_servers(account);
        }
    }

    /// Keeps `name` on the account's own send-as address, for a provider
    /// that does not tell the client what its person sends as. Microsoft
    /// gives a name at sign-in, and `offered::reads_send_as` asks only
    /// Gmail.
    fn keep_send_as_name(&self, account: &Account, name: Option<String>) {
        if let Some(app) = self.app.upgrade() {
            mailrs_client::add_account::added::keep_name(
                &crate::app::AppSettings(&app),
                account,
                name,
            );
        }
    }

    /// Searches for the new account's calendar, contacts and rules
    /// servers once it is running, so adding it waits on no DNS. Contacts
    /// switch on when a CardDAV server is found.
    fn look_for_servers(self: &Rc<Self>, account: &Account) {
        let (win, account) = (Rc::clone(self), account.clone());
        glib::spawn_future_local(async move {
            let Some(app) = win.app.upgrade() else {
                return;
            };
            if mailrs_client::add_account::added::look_for_servers(
                &win.core,
                &crate::app::AppSettings(&app),
                &account,
            )
            .await
            {
                win.refresh_accounts(Reload::Yes);
            }
        });
    }

    /// Runs `browser`'s sign-in for Sign In Again, Grant Access and the
    /// banner. With `address`, a sign-in that comes back as another
    /// address is refused. Add Account runs its own sign-in inside the
    /// dialog.
    fn sign_in_in_browser(self: &Rc<Self>, browser: Browser, address: Option<String>) {
        let held = address
            .as_deref()
            .filter(|_| browser == Browser::Google)
            .and_then(|address| {
                let app = self.app.upgrade()?;
                let account = app
                    .accounts()
                    .into_iter()
                    .filter(|account| account.email.eq_ignore_ascii_case(address))
                    .max_by_key(|account| account.provider == mailrs_domain::Provider::Gmail)?;
                app.google_sign_in(account.id)
            });
        match browser::route(&self.core, browser, address.as_deref(), held.as_ref()) {
            browser::Route::Go => {}
            browser::Route::OwnProject { address } => {
                return self.present_add_account(Opening::OwnProject {
                    start: OwnStart::Resume,
                    address: Some(address),
                });
            }
            browser::Route::NoGoogle => return self.no_google_sign_in(),
            browser::Route::NoMicrosoft => {
                return self.no_sign_in(&gettext(
                    "This copy of Penguin Mail was built without Microsoft sign-in.",
                ));
            }
        }
        if self.authorizing.replace(true) {
            // The first wait goes on listening for the browser, so the
            // same address works again once the tab is gone.
            let url = self.sign_in_url.borrow().clone();
            if let Some(url) = url {
                gtk::UriLauncher::new(&url).launch(
                    Some(&self.window),
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
            return self.toast(&gettext("Continue in your browser"));
        }
        let (urls, opened) = async_channel::unbounded::<String>();
        let (window, this) = (self.window.clone(), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            while let Ok(url) = opened.recv().await {
                if let Some(this) = this.upgrade() {
                    this.sign_in_url.replace(Some(url.clone()));
                }
                gtk::UriLauncher::new(&url).launch(Some(&window), gio::Cancellable::NONE, |_| {});
            }
        });
        self.toast(&gettext("Continue in your browser"));
        // The wait runs until the browser comes back or gives up; nothing
        // here cancels it, so the sender lives as long as the run.
        let (keep, cancel) = async_channel::bounded::<()>(1);
        let again = address.clone();
        let wanted = address.map_or(Wanted::Anyone, Wanted::Only);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let signed = this
                .core
                .sign_in_in_browser(browser, urls, wanted, cancel, None)
                .await;
            drop(keep);
            match signed {
                Ok((account, _)) => {
                    this.toast(&signed_in_toast(browser, &account));
                    if let Some(app) = this.app.upgrade() {
                        app.signed_in(&account);
                    }
                    this.refresh_accounts(Reload::Yes);
                }
                // The account's own project is gone from this computer:
                // the setup takes the key again, or the project kept from
                // an earlier setup.
                Err(err)
                    if matches!(
                        err.downcast_ref::<mailrs_sync::sign_in::BrowserSignInError>(),
                        Some(mailrs_sync::sign_in::BrowserSignInError::OwnClientMissing)
                    ) =>
                {
                    let start = match this.core.saved_project().await {
                        Some(own) => OwnStart::Saved(own),
                        None => OwnStart::At(mailrs_client::own_project::Step::File),
                    };
                    this.present_add_account(Opening::OwnProject {
                        start,
                        address: again,
                    });
                }
                Err(err) => this.toast(&err.to_string()),
            }
            this.authorizing.set(false);
            this.sign_in_url.replace(None);
        });
    }

    /// Says that this copy cannot sign in to Google itself, with a button
    /// to the setup of the person's own Google project, which can.
    fn no_google_sign_in(self: &Rc<Self>) {
        let toast = adw::Toast::builder()
            .title(toast_title(&gettext(
                "This copy of Penguin Mail was built without Google sign-in.",
            )))
            // Translators: Google is a name; keep it as it is.
            .button_label(gettext("Set up your own Google project"))
            .timeout(10)
            .build();
        let this = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.present_add_account(Opening::OwnProject {
                    start: OwnStart::Resume,
                    address: None,
                });
            }
        });
        self.toasts.add_toast(toast);
    }

    /// Says `reason`, with a button to the releases, whose builds can sign in.
    fn no_sign_in(&self, reason: &str) {
        let toast = adw::Toast::builder()
            .title(toast_title(reason))
            .button_label(gettext("Get a Release"))
            .timeout(10)
            .build();
        let window = self.window.clone();
        toast.connect_button_clicked(move |_| {
            gtk::UriLauncher::new(RELEASES).launch(Some(&window), gio::Cancellable::NONE, |_| {});
        });
        self.toasts.add_toast(toast);
    }

    /// The accounts, as the app holds them.
    fn accounts(&self) -> Vec<Account> {
        self.app
            .upgrade()
            .map(|app| app.accounts())
            .unwrap_or_default()
    }

    /// The accounts with mail: what a mailbox lists and what the mail
    /// buttons are worded for. A calendar account is not among them.
    fn mail_accounts(&self) -> Vec<Account> {
        self.app
            .upgrade()
            .map(|app| app.mail_accounts())
            .unwrap_or_default()
    }

    fn account(&self, account_id: AccountId) -> Option<Account> {
        self.app.upgrade()?.account(account_id)
    }

    /// What `account_id` offers, or everything while it has not started.
    pub(super) fn offers(&self, account_id: AccountId) -> Offers {
        let running = self.core.account(account_id);
        let offers =
            mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
        // The demo's account on the IMAP route runs on the sample Gmail
        // fake, which reaches everything; the screenshot shows what a real
        // one lacks.
        let imap = self
            .app
            .upgrade()
            .and_then(|app| app.google_sign_in(account_id))
            .is_some_and(|sign_in| sign_in.route() == mailrs_domain::MailRoute::Imap);
        if self.core.demo && imap {
            return Offers {
                calendar: false,
                contacts: false,
                rules: false,
                auto_reply: false,
                ..offers
            };
        }
        offers
    }

    /// What `account_id`'s own consent left withheld, or nothing while it
    /// has not started.
    pub(super) fn withheld(&self, account_id: AccountId) -> Withheld {
        let running = self.core.account(account_id);
        mailrs_client::offered::withheld_for(running.as_ref().map(|sync| sync.services()))
    }

    fn labels(&self) -> HashMap<AccountId, Vec<Label>> {
        self.app
            .upgrade()
            .map(|app| app.labels())
            .unwrap_or_default()
    }

    fn labels_of(&self, account_id: AccountId) -> Vec<Label> {
        self.app
            .upgrade()
            .map(|app| app.labels_of(account_id))
            .unwrap_or_default()
    }

    fn label_order(&self, account_id: AccountId) -> HashMap<String, i64> {
        if let Some(account) = self.account(account_id)
            && let Some(ids) = self
                .settings()
                .sidebar
                .label_order
                .get(&format!("account:{}", account.key().to_ascii_lowercase()))
        {
            return ids
                .iter()
                .enumerate()
                .map(|(position, id)| (id.clone(), position as i64))
                .collect();
        }
        self.app
            .upgrade()
            .map(|app| app.label_order(account_id))
            .unwrap_or_default()
    }

    fn confirm_remove(self: &Rc<Self>, account: Account) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            // What a POP3 account's removal loses depends on whether its
            // setting has already taken mail off the server.
            let remove = if account.provider == Provider::Pop3 {
                let account_id = account.id;
                this.core
                    .read(move |c| mailrs_store::accounts::pop3_remove(c, account_id))
                    .await
                    .unwrap_or(RemoveSetting::Downloaded)
            } else {
                RemoveSetting::Never
            };
            // The server sends what it holds whether or not the account is
            // here, so those messages are called back first.
            let (outbox, account_id) = (this.core.outbox(), account.id);
            // Not knowing is not zero: removing the account then would
            // leave the server to send what it holds.
            let held = match this
                .core
                .call(async move { outbox.held_count(account_id).await })
                .await
            {
                Ok(held) => held,
                Err(err) => {
                    return this.toast(&with_reason(
                        &gettext("Could not check for messages the server holds to send later, so {account} stays: {reason}"),
                        &err,
                        &[("account", &account.email)],
                    ));
                }
            };
            // Every message of the account that has not gone out is deleted
            // with it, so the count is not the held ones alone.
            let outbox = this.core.outbox();
            let unsent = match this
                .core
                .call(async move { outbox.unsent_count(account_id).await })
                .await
            {
                Ok(unsent) => unsent,
                Err(err) => {
                    return this.toast(&with_reason(
                        &gettext(
                            "Could not check for unsent messages, so {account} stays: {reason}",
                        ),
                        &err,
                        &[("account", &account.email)],
                    ));
                }
            };
            let mut body = mailrs_client::offered::remove_account_body(&account, remove);
            for line in [
                mailrs_client::offered::unsent_line(unsent),
                mailrs_client::offered::held_back_line(held),
            ]
            .into_iter()
            .flatten()
            {
                body = format!("{body}\n\n{line}");
            }
            let title = fill(
                &gettext("Remove {account}?"),
                &[("account", &account.email)],
            );
            if account.provider == Provider::Local {
                match confirm(&title, &body, &gettext("Remove"), Tone::Destructive)
                    .or_export(&this.window)
                    .await
                {
                    Answer::Go => {}
                    Answer::Export => return this.export_place(account.id),
                    Answer::No => return,
                }
            } else {
                let question = confirm(&title, &body, &gettext("Remove"), Tone::Destructive);
                if !question.ask(&this.window).await {
                    return;
                }
            }
            if unsent > 0 {
                let outbox = this.core.outbox();
                let left = match this
                    .core
                    .call(async move { outbox.call_back_account(account_id).await })
                    .await
                {
                    Ok(left) => left,
                    Err(err) => {
                        return this.toast(&with_reason(
                            &gettext(
                                "Could not save its unsent messages, so {account} stays: {reason}",
                            ),
                            &err,
                            &[("account", &account.email)],
                        ));
                    }
                };
                this.scheduled_changed();
                if let Some(lines) = mailrs_client::offered::left_behind_lines(&left) {
                    let question =
                        confirm(&title, &lines, &gettext("Remove Anyway"), Tone::Destructive);
                    if !question.ask(&this.window).await {
                        return;
                    }
                }
            }
            if this.conversation.read(|o| o.account_id) == Some(account.id) {
                this.conversation.leave();
            }
            let email = account.email.clone();
            match this.core.remove_account(account).await {
                Ok(removed) => this.toast(&removed.line(&email)),
                Err(err) => this.toast(&with_reason(
                    &gettext("Could not remove {account}: {reason}"),
                    &err,
                    &[("account", &email)],
                )),
            }
            this.refresh_accounts(Reload::Yes);
        });
    }

    // ---- Actions, menu, and keys -------------------------------------------

    fn install_actions(self: &Rc<Self>) {
        let view = Rc::clone(&self.conversation);
        self.install_outbox_actions(&self.actions, &view);
        self.install_main_actions();
        self.install_empty_trash();
        self.install_read_folder();
        self.install_inbox_mute();
        self.install_favorite();
        let remind_at = gio::SimpleAction::new("remind-at", Some(glib::VariantTy::INT64));
        let weak = Rc::downgrade(self);
        remind_at.connect_activate(move |_, parameter| {
            if let (Some(win), Some(at)) = (weak.upgrade(), parameter.and_then(|p| p.get::<i64>()))
                && win.runs_here("remind-at")
            {
                let view = Rc::clone(&win.conversation);
                win.remind(&view, at);
            }
        });
        self.actions.add_action(&remind_at);
        let flag_color = gio::SimpleAction::new("flag-color", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        flag_color.connect_activate(move |_, parameter| {
            let (Some(win), Some(name)) =
                (weak.upgrade(), parameter.and_then(|p| p.get::<String>()))
            else {
                return;
            };
            if !win.runs_here("flag-color") {
                return;
            }
            win.flag(name.parse().ok());
        });
        self.actions.add_action(&flag_color);
        let go = gio::SimpleAction::new("go-mailbox", Some(glib::VariantTy::INT32));
        let weak = Rc::downgrade(self);
        go.connect_activate(move |_, parameter| {
            if let (Some(win), Some(position)) =
                (weak.upgrade(), parameter.and_then(|p| p.get::<i32>()))
            {
                // A mailbox opens in the mail, whichever space showed.
                win.show_space(mailrs_client::settings::Space::Mail);
                win.go_to_mailbox(position as usize);
            }
        });
        self.actions.add_action(&go);
        let go_to = gio::SimpleAction::new("go-to", Some(glib::VariantTy::STRING));
        let weak = Rc::downgrade(self);
        go_to.connect_activate(move |_, parameter| {
            if let (Some(win), Some(name)) =
                (weak.upgrade(), parameter.and_then(|p| p.get::<String>()))
            {
                win.show_space(mailrs_client::settings::Space::Mail);
                win.go_to_named(&name);
            }
        });
        self.actions.add_action(&go_to);

        let with_account = |name: &str, run: AccountAction| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::INT64));
            let weak = Rc::downgrade(self);
            let gate = name.to_string();
            action.connect_activate(move |_, parameter| {
                let (Some(win), Some(id)) =
                    (weak.upgrade(), parameter.and_then(|p| p.get::<i64>()))
                else {
                    return;
                };
                // One action serves every account's menu, so it turns away
                // an account that lacks what the action opens.
                if !mailrs_client::offered::account_action_on(&gate, win.offers(id)) {
                    return;
                }
                if let Some(account) = win.account(id) {
                    run(&win, account);
                }
            });
            self.actions.add_action(&action);
        };
        with_account(
            "account-check",
            Box::new(|win, account| win.core.poke(account.id)),
        );
        with_account(
            "account-reconnect",
            Box::new(|win, account| win.sign_in_again(account)),
        );
        with_account(
            "account-rules",
            Box::new(|win, account| win.show_rules(account)),
        );
        with_account(
            "account-switch-jmap",
            Box::new(|win, account| win.switch_to_jmap(account)),
        );
        with_account(
            "account-manage-folders",
            Box::new(|win, account| {
                crate::ui::manage_folders::present(&win.core, &win.window, account)
            }),
        );
        with_account(
            "account-not-downloading",
            Box::new(|win, account| win.show_not_downloading(account)),
        );
        with_account(
            "account-hide-my-email",
            Box::new(|win, account| win.show_hide_my_email(Some(account.id))),
        );
        with_account(
            "account-rename",
            Box::new(|win, account| win.rename_account(account)),
        );
        with_account(
            "account-up",
            Box::new(|win, account| win.move_account(account, -1)),
        );
        with_account(
            "account-down",
            Box::new(|win, account| win.move_account(account, 1)),
        );
        with_account(
            "account-new-label",
            Box::new(|win, account| win.new_label(account.id, None)),
        );
        for (name, run) in [
            (
                "label-rename",
                (|win: &Rc<MainWindow>, account, label| win.rename_label(account, label))
                    as fn(&Rc<MainWindow>, AccountId, String),
            ),
            ("label-delete", |win, account, label| {
                win.delete_label(account, label)
            }),
            ("label-new-inside", |win, account, label| {
                win.new_label_inside(account, label)
            }),
            ("label-up", |win, account, label| {
                win.move_label(account, label, -1)
            }),
            ("label-down", |win, account, label| {
                win.move_label(account, label, 1)
            }),
        ] {
            let action = gio::SimpleAction::new(
                name,
                Some(&glib::VariantType::new("(xs)").expect("valid type")),
            );
            let weak = Rc::downgrade(self);
            action.connect_activate(move |_, parameter| {
                let (Some(win), Some((account, label))) = (
                    weak.upgrade(),
                    parameter.and_then(|p| p.get::<(i64, String)>()),
                ) else {
                    return;
                };
                run(&win, account, label);
            });
            self.actions.add_action(&action);
        }
        with_account(
            "account-vacation",
            Box::new(|win, account| win.show_vacation(account)),
        );
        with_account(
            "account-signature",
            Box::new(|win, account| win.show_preferences_for(Some(account.email))),
        );
        with_account(
            "account-certificate",
            Box::new(|win, account| win.review_certificate(account.id)),
        );
        with_account(
            "account-contacts-server",
            Box::new(|win, account| win.show_contacts_server(account)),
        );
        with_account(
            "account-remove",
            Box::new(|win, account| win.confirm_remove(account)),
        );

        shortcuts::apply(&self.settings());
        self.window.add_controller(shortcuts::main_chords());
        shortcuts::lock_from_dialogs(&self.window);
        self.watch_seen(&self.conversation, self.window.upcast_ref());

        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            // A contact form with unsaved changes asks before the window
            // takes it along, as it does for each other way out of it.
            if let Some(win) = weak.upgrade()
                && win.contacts.has_unsaved_form()
            {
                let window = win.window.clone();
                win.contacts.leave_form(move |contacts| {
                    contacts.form_dirty.set(false);
                    glib::idle_add_local_once(move || window.close());
                });
                return glib::Propagation::Stop;
            }
            if let (Some(win), Some(app)) =
                (weak.upgrade(), weak.upgrade().and_then(|w| w.app.upgrade()))
            {
                // A maximized window keeps its unmaximized default size,
                // so the next start can come back from maximized too.
                let (width, height) = win.window.default_size();
                app.change_settings(mailrs_client::settings::Change::WindowSize(
                    mailrs_client::settings::WindowSize {
                        width,
                        height,
                        maximized: win.window.is_maximized(),
                    },
                ));
                win.dock_assistant(false);
                win.conversation.stop_rendering();
                win.previews.forget_decrypted();
                // Nobody is left to read how a message action they picked
                // went. The ones new mail runs go on in the tray.
                mailrs_client::message_actions::stop_picked();
                // A held calendar change whose Undo toast is still up
                // must not vanish with the window: nothing else would
                // queue it (AGENTS.md "Late answers", carried from Task 4).
                win.calendar.commit_all_now();
                win.contacts.send_held_deletes();
                app.forget_window(&win);
            }
            glib::Propagation::Proceed
        });
    }

    fn install_menu(&self) {
        let menu = gio::Menu::new();
        // Shown only while the calendar is: the action is off in Mail.
        let calendar = gio::Menu::new();
        let refresh = gio::MenuItem::new(Some(&gettext("Refresh")), Some("win.refresh-calendar"));
        refresh.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        calendar.append_item(&refresh);
        let declined = gio::MenuItem::new(
            Some(&gettext("Show Declined Events")),
            Some("win.show-declined-events"),
        );
        declined.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        calendar.append_item(&declined);
        let print = gio::MenuItem::new(Some(&gettext("Print…")), Some("win.print-week"));
        print.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
        print.set_attribute_value(
            "accel",
            Some(&crate::ui::primary_accelerator("<Primary>p").to_variant()),
        );
        calendar.append_item(&print);
        menu.append_section(None, &calendar);
        let first = gio::Menu::new();
        // The header in both spaces carries a button for this now (R12);
        // the menu item stays too, so its key shows here as well.
        let assistant = gio::MenuItem::new(Some(&gettext("Assistant")), Some("win.assistant"));
        assistant.set_attribute_value(
            "accel",
            Some(&crate::ui::primary_accelerator("<Primary>j").to_variant()),
        );
        first.append_item(&assistant);
        first.append(Some(&gettext("Check for Mail")), Some("win.check"));
        first.append(Some(&gettext("Contacts")), Some("win.contacts"));
        first.append(Some(&gettext("Add Account…")), Some("win.add-account"));
        first.append(Some(&gettext("Import Mail…")), Some("win.import-mail"));
        first.append(Some(&gettext("New Smart Mailbox…")), Some("win.smart-new"));
        first.append(Some(&gettext("Hide My Email…")), Some("win.hide-my-email"));
        menu.append_section(None, &first);
        if self.app.upgrade().is_some_and(|app| app.can_update()) {
            menu.append_section(None, &self.update_menu);
        }
        let second = gio::Menu::new();
        second.append(
            Some(&gettext("Customize Toolbar…")),
            Some("win.customize-toolbar"),
        );
        second.append(
            Some(&gettext("Customize Mailboxes…")),
            Some("win.customize-mailboxes"),
        );
        second.append(Some(&gettext("Preferences")), Some("win.preferences"));
        second.append(Some(&gettext("Keyboard Shortcuts")), Some("win.shortcuts"));
        second.append(Some(&gettext("About Penguin Mail")), Some("win.about"));
        second.append(Some(&gettext("Donate")), Some("win.donate"));
        second.append(Some(&gettext("Quit")), Some("win.quit"));
        menu.append_section(None, &second);
        let button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .primary(true)
            .tooltip_text(gettext("Main Menu"))
            .build();
        crate::ui::name(&button, &gettext("Main Menu"));
        crate::ui::name_menu_items_of(&button);
        button.set_has_frame(false);
        button.set_valign(gtk::Align::Center);
        self.sidebar.header.append(&button);
    }

    fn install_keys(self: &Rc<Self>) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| match weak.upgrade() {
            Some(win) => win.letter_pressed(key, modifiers),
            None => glib::Propagation::Proceed,
        });
        self.window.add_controller(keys);
    }

    /// Ctrl+F: find inside the message when the reader is in it, and
    /// search the mailbox everywhere else. The two share the key and
    /// never the focus. A separate window has no mailbox to search.
    fn find(self: &Rc<Self>, view: &ConversationView) {
        match view.detached() || view.has_focus() && !self.files_up() {
            true => view.open_find(),
            false if self.files_up() => self.files.focus_search(),
            false => self.list.open_search(),
        }
    }

    /// Whether Escape has a selection of several rows or a search to close.
    fn has_selection_to_clear(&self) -> bool {
        !self.conversation.finding()
            && (self.list.selected_count() > 1
                || self.list.search_open()
                || self.reading_alone()
                || self.reading_below())
    }

    /// Whether the list has folded behind the open conversation, so Escape
    /// can take the person back to it.
    fn reading_alone(&self) -> bool {
        self.nav.is_collapsed() && self.nav.shows_content()
    }

    /// Whether the focus is in the message under the list, so Escape can
    /// take the person back up to it.
    fn reading_below(&self) -> bool {
        self.above.stacked()
            && gtk::prelude::GtkWindowExt::focus(&self.window)
                .is_some_and(|w| w.is_ancestor(&self.conversation.page))
    }

    /// Back to the list: a narrow window shows it, and one with the message
    /// under the list moves the focus up.
    fn back_to_list(&self) {
        self.nav.set_show_content(false);
        if self.above.stacked() {
            self.list.focus_selected();
        }
    }

    /// Escape: drops a selection of several rows, or else closes the search.
    fn clear_selection(&self) {
        if self.list.selected_count() > 1 {
            self.list.unselect();
            self.conversation.leave();
        } else if self.list.search_open() {
            self.list.close_search();
        } else if self.reading_alone() {
            self.nav.set_show_content(false);
            self.list.focus_selected();
        } else if self.reading_below() {
            self.list.focus_selected();
        }
    }

    /// Moves the same pane, keeping its chat and any approval in place.
    fn detach_assistant(self: &Rc<Self>) {
        self.assistant_split.set_show_sidebar(false);
        self.assistant_split.set_sidebar(None::<&gtk::Widget>);
        if let Some(bar) = &self.assistant_top_bar {
            self.toolbar_heights.remove_widget(bar);
        }
        self.assistant.page.remove_css_class("assistant-docked");
        self.assistant
            .page
            .set_top_bar_style(adw::ToolbarStyle::Flat);
        let window = adw::Window::builder()
            .title(gettext("Assistant"))
            .default_width(440)
            .default_height(700)
            .content(&self.assistant.page)
            .build();
        window.set_application(self.window.application().as_ref());
        track_dark_class(&window);
        self.assistant.header.set_show_end_title_buttons(true);
        self.assistant.close.set_visible(false);
        self.assistant.detach.set_icon_name("view-restore-symbolic");
        self.assistant
            .detach
            .set_tooltip_text(Some(&gettext("Dock")));
        super::name(&self.assistant.detach, &gettext("Dock"));
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(win) = weak.upgrade() {
                win.dock_assistant(false);
            }
            glib::Propagation::Stop
        });
        *self.assistant_window.borrow_mut() = Some(window.clone());
        self.sync_assistant_toggle();
        window.present();
        self.assistant.focus();
    }

    fn dock_assistant(&self, show: bool) {
        let Some(window) = self.assistant_window.borrow_mut().take() else {
            return;
        };
        window.set_content(None::<&gtk::Widget>);
        self.assistant.header.set_show_end_title_buttons(true);
        self.assistant_split.set_sidebar(Some(&self.assistant.page));
        if let Some(bar) = &self.assistant_top_bar {
            self.toolbar_heights.add_widget(bar);
        }
        self.assistant.page.add_css_class("assistant-docked");
        self.assistant
            .page
            .set_top_bar_style(adw::ToolbarStyle::Flat);
        self.assistant
            .close
            .set_visible(self.assistant_split.is_collapsed());
        self.assistant.detach.set_icon_name("window-new-symbolic");
        self.assistant
            .detach
            .set_tooltip_text(Some(&gettext("Detach")));
        super::name(&self.assistant.detach, &gettext("Detach"));
        self.assistant_split.set_show_sidebar(show);
        window.destroy();
        self.sync_assistant_toggle();
        if show {
            self.assistant.focus();
        }
    }

    /// Shows the assistant beside the mail and puts the cursor in it, or
    /// hides it again.
    fn toggle_assistant(&self) {
        let detached = self.assistant_window.borrow().clone();
        if let Some(window) = detached {
            window.present();
            self.assistant.focus();
            return;
        }
        let show = !self.assistant_split.shows_sidebar();
        self.assistant_split.set_show_sidebar(show);
        if show {
            self.assistant.focus();
        }
    }

    /// Opens the assistant beside the mail if it is closed, and asks it to
    /// summarize the conversation on screen, as the suggestion in an empty
    /// chat does.
    fn analyze(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        action: mailrs_client::assistant::Analysis,
    ) {
        if view.detached() {
            return;
        }
        let detached = self.assistant_window.borrow().clone();
        if let Some(window) = detached {
            window.present();
        } else {
            self.assistant_split.set_show_sidebar(true);
        }
        match view.read(mailrs_client::assistant::analysis_context) {
            Some(Ok(context)) => self.assistant.analyze(action, context),
            Some(Err(problem)) => self.toast(&problem),
            None => self.toast(&gettext("Open a conversation first.")),
        }
    }

    /// Offers Summarize above the conversation while the assistant has a
    /// model to answer with.
    fn offer_summary(&self) {
        let offered = self.settings_with(|s| mailrs_client::assistant::offers_summary(&s.ai));
        self.conversation.offer_summary(offered);
    }

    /// Shows or hides the assistant toggle in the reading pane's and the
    /// calendar's headers, and keeps it pressed with the panel (R12).
    fn sync_assistant_toggle(&self) {
        let panel_open =
            self.assistant_split.shows_sidebar() || self.assistant_window.borrow().is_some();
        let docked =
            self.assistant_split.shows_sidebar() && self.assistant_window.borrow().is_none();
        self.conversation.set_assistant_docked(docked);
        self.above.set_assistant_docked(docked);
        self.calendar.set_assistant_docked(docked);
        let state =
            self.settings_with(|s| mailrs_client::assistant::assistant_toggle(&s.ai, panel_open));
        for button in [
            &self.conversation.assistant_toggle,
            &self.calendar.assistant_toggle,
        ] {
            button.set_visible(state.visible);
            button.set_active(state.pressed);
        }
    }

    /// True when the focus is in the message itself, where Ctrl+A selects text.
    fn reading_text(&self) -> bool {
        GtkWindowExt::focus(&self.window).is_some_and(|focus| crate::web::holds_focus(&focus))
    }

    /// Whether a letter key may not act on the page: a dialog is up, or the
    /// focus is in a text field or a popover.
    fn typing(&self) -> bool {
        !super::letters_free(Some(self.window.clone().upcast()))
    }

    fn compose_new(self: &Rc<Self>) {
        let wrote = self
            .app
            .upgrade()
            .is_some_and(|app| app.new_message(self.account_in_view(), ""));
        if !wrote {
            // Calendar accounts alone have no mail to write from.
            let lacking = match self.accounts().is_empty() {
                true => gettext("Add an account first"),
                false => gettext("Add a mail account first"),
            };
            self.toast(&lacking);
        }
    }

    /// Opens a thread from outside the window, such as a notification, and
    /// answers it when `then` asks for that.
    pub fn reveal(self: &Rc<Self>, account_id: AccountId, thread_id: String, then: Reveal) {
        self.show_mail();
        // The click names a thread; the Startup account must not pull the
        // window to another inbox after it.
        self.startup_account_applied.set(true);
        self.list.filters.clear();
        // Selecting a row before the list's rows land finds nothing, so
        // the feed holds the thread until the first page is on screen.
        self.listing.reveal((account_id, thread_id, then));
    }

    /// Selects a thread [`MainWindow::reveal`] asked for, now that the
    /// list holds its row, and answers it when `then` asks for that.
    fn select_revealed(self: &Rc<Self>, account_id: AccountId, thread_id: String, then: Reveal) {
        self.list.select(account_id, &thread_id, None);
        let listed = self
            .list
            .selected_rows()
            .iter()
            .any(|row| row.account_id == account_id && row.id == thread_id);
        if !listed {
            // The chosen category or a filter hides the mail the click is
            // about, so no row holds it: open it without one.
            self.open_invitation_mail(account_id, thread_id.clone());
        }
        if then == Reveal::Reply {
            let this = Rc::clone(self);
            glib::spawn_future_local(async move {
                this.reply_when_open(account_id, &thread_id).await;
            });
        }
    }

    /// Answers a thread once the conversation has it, with its body rather
    /// than its snippet where the wait is long enough for Gmail to answer.
    async fn reply_when_open(self: &Rc<Self>, account_id: AccountId, thread_id: &str) {
        let waiting = Replying(Rc::clone(self));
        reveal::reply_when_open(&waiting, account_id, thread_id, reveal::REVEAL_WAIT).await;
    }

    /// Imports a little old mail into the demo, for screenshots.
    fn demo_place(self: &Rc<Self>) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let batch = [
                ("Archive 2019", false),
                ("Family", false),
                ("Invoices", true),
            ]
            .map(|(folder, read)| mailrs_sync::Imported {
                folder: vec![folder.to_string()],
                raw: format!(
                    "From: Sam Reed <sam@example.org>\r\nSubject: {folder}, spring\r\n\
                         Message-ID: <{folder}@example.org>\r\n\r\nThe papers you asked for.\r\n"
                )
                .into_bytes(),
                read,
                date: Some(1_550_000_000_000),
                ..Default::default()
            })
            .to_vec();
            let kept = async {
                let place = this.core.import_place().await?;
                this.core.keep_imported(place, batch).await
            };
            match kept.await {
                Ok(_) => this.refresh_accounts(Reload::Yes),
                Err(err) => tracing::warn!(%err, "could not fill the demo's imported mail"),
            }
        });
    }

    /// Screenshot hooks, honoured only in demo mode: `MAILRS_DEMO_OPEN`
    /// opens a thread by id, `MAILRS_DEMO_SEARCH` runs a search,
    /// `MAILRS_DEMO_COMPOSE=reply` opens a reply to the open thread,
    /// `MAILRS_DEMO_MESSAGE_MENU` right-clicks the message at that
    /// position in the open thread, `MAILRS_DEMO_LOAD_IMAGES` presses the
    /// remote-image banner's button for the open thread,
    /// `MAILRS_DEMO_OFFLINE` shows the
    /// calendar's offline line as if a sync just failed,
    /// `MAILRS_DEMO_ADD_ACCOUNT` opens Add Account on one of its stages
    /// (see `ui::add_account::preview`), `MAILRS_DEMO_FIRST_RUN` shows the
    /// first-run page over the sample accounts, and
    /// `MAILRS_DEMO_PREFERENCES` opens Preferences on a page by name,
    /// `MAILRS_DEMO_NEW_MAIL` hands the messages it lists, by id with
    /// commas between, to the message actions as new mail,
    /// and `MAILRS_DEMO_ACTION` activates a window action such as
    /// `shortcuts`, or one with a target such as `account-rules(int64
    /// 1)`. With a thread to open, the action waits for it, so
    /// `toggle-vip` has a sender to add.
    pub fn run_demo_script(self: &Rc<Self>) {
        if !self.core.demo {
            return;
        }
        let this = Rc::clone(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
            if std::env::var_os("MAILRS_DEMO_OPEN").is_none() {
                this.run_demo_action();
            }
            if let Ok(stage) = std::env::var("MAILRS_DEMO_ADD_ACCOUNT") {
                this.present_add_account(Opening::Preview(stage));
            }
            if std::env::var_os("MAILRS_DEMO_PLACE").is_some() {
                this.demo_place();
            }
            if std::env::var_os("MAILRS_DEMO_OFFLINE").is_some() {
                this.calendar.synced(true);
                this.calendar.synced(false);
            }
            if std::env::var_os("MAILRS_DEMO_ASSISTANT_CARD").is_some() {
                this.assistant_split.set_show_sidebar(true);
                this.assistant.demo_card();
            }
            if let Ok(page) = std::env::var("MAILRS_DEMO_PREFERENCES") {
                this.show_preferences_page(&page);
            }
            if let (Ok(ids), Some(app)) =
                (std::env::var("MAILRS_DEMO_NEW_MAIL"), this.app.upgrade())
            {
                let ids: Vec<String> = ids.split(',').map(str::to_string).collect();
                app.demo_new_mail(&ids);
            }
            if let Ok(mode) = std::env::var("MAILRS_DEMO_TASKS") {
                let tasks = Rc::clone(&this.tasks);
                glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                    tasks.demo_script(&mode);
                });
            }
            if let Ok(query) = std::env::var("MAILRS_DEMO_SEARCH") {
                this.list.open_search();
                this.list.search_entry.set_text(&query);
                this.search_entered(query);
            }
            if let Ok(thread_id) = std::env::var("MAILRS_DEMO_OPEN") {
                let finder = Rc::clone(&this);
                glib::spawn_future_local(async move {
                    let key = thread_id.clone();
                    let found = finder
                        .core
                        .read(move |c| mailrs_store::threads::account_of(c, &key))
                        .await;
                    if let Ok(Some(account_id)) = found {
                        finder.list.select(account_id, &thread_id, None);
                        let replier = Rc::clone(&finder);
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(900),
                            move || {
                                if std::env::var("MAILRS_DEMO_COMPOSE").as_deref() == Ok("reply") {
                                    replier.reply(&replier.conversation, ReplyKind::Reply);
                                }
                                if let Ok(position) = std::env::var("MAILRS_DEMO_MESSAGE_MENU")
                                    && let Ok(position) = position.parse()
                                {
                                    replier.conversation.ask_message_menu(position);
                                }
                                if std::env::var_os("MAILRS_DEMO_LOAD_IMAGES").is_some() {
                                    replier.load_images_once(&replier.conversation);
                                }
                                if let Ok(index) = std::env::var("MAILRS_DEMO_OPEN_ATTACHMENT")
                                    && let Ok(index) = index.parse::<usize>()
                                    && let Some(id) = replier
                                        .conversation
                                        .read(|open| open.messages.last().map(|m| m.id.clone()))
                                        .flatten()
                                {
                                    replier.preview_attachment_from(
                                        &replier.conversation,
                                        id,
                                        index,
                                    );
                                }
                                if let Ok(how) = std::env::var("MAILRS_DEMO_CARD") {
                                    replier.demo_link_card(&how, 0);
                                }
                                replier.run_demo_action();
                            },
                        );
                    }
                });
            }
        });
    }

    /// `MAILRS_DEMO_CARD=linked|stale|report`: files a calendar link for the
    /// open thread's first card, as if its events had been added from the
    /// version it shows (`linked`) or from an older one (`stale`), or
    /// presses Report a Mistake on it (`report`), once the card is on the
    /// page.
    fn demo_link_card(self: &Rc<Self>, how: &str, tries: u32) {
        let (stale, how) = (how == "stale", how.to_string());
        let this = Rc::clone(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            let card = this
                .conversation
                .read(|open| open.first_card().map(|card| (open.account_id, card)))
                .flatten();
            let Some((account_id, (id, version))) = card else {
                if tries < 40 {
                    this.demo_link_card(&how, tries + 1);
                }
                return;
            };
            if how == "report" {
                let view = Rc::clone(&this.conversation);
                this.card_action(&view, mailrs_client::render::cards::Act::Report(id));
                return;
            }
            let synced = if stale { 1 } else { version };
            let filed = vec![mailrs_store::bookings::Filed {
                part: String::new(),
                calendar: "primary".into(),
                uid: "booking-demo@penguin-mail".into(),
                event_id: "demo".into(),
                event_start: 0,
            }];
            let window = Rc::clone(&this);
            glib::spawn_future_local(async move {
                let Some(sync) = window.core.account(account_id) else {
                    return;
                };
                let _ = window
                    .core
                    .call_for(account_id, async move {
                        sync.booking_filed(id, synced, filed).await
                    })
                    .await;
                window.conversation.card_synced(id, Some(synced));
            });
        });
    }

    /// Activates the window action `MAILRS_DEMO_ACTION` names, if any.
    fn run_demo_action(&self) {
        let Ok(detailed) = std::env::var("MAILRS_DEMO_ACTION") else {
            return;
        };
        match gio::Action::parse_detailed_name(&detailed) {
            Ok((name, target)) => {
                let _ = WidgetExt::activate_action(
                    &self.window,
                    &format!("win.{name}"),
                    target.as_ref(),
                );
            }
            Err(err) => tracing::warn!(action = %detailed, error = %err, "unreadable demo action"),
        }
    }

    fn settings(&self) -> Settings {
        self.settings_with(Settings::clone)
    }

    /// What `read` makes of the preferences. Most callers want one field,
    /// and a list load asks several times, so this spares a copy of them
    /// all.
    fn settings_with<R>(&self, read: impl FnOnce(&Settings) -> R) -> R {
        match self.app.upgrade() {
            Some(app) => app.settings_with(read),
            None => read(&Settings::default()),
        }
    }

    /// Shows the Contacts space.
    fn show_contacts(self: &Rc<Self>) {
        self.show_space(mailrs_client::settings::Space::Contacts);
    }

    /// A search key while Contacts shows: the contacts search takes it.
    pub(super) fn contacts_page_key(self: &Rc<Self>, _name: &str) {
        self.contacts.focus_search();
    }

    fn show_preferences(self: &Rc<Self>) {
        self.show_preferences_for(None);
    }

    /// Says which tasks a reply just finished, with Undo.
    pub(super) fn tasks_answered(self: &Rc<Self>, done: Vec<mailrs_client::tasks::Done>) {
        if let Some(said) = mailrs_client::tasks::change::answered(done) {
            self.offer_task_undo(&said.words, said.undo);
        }
    }

    /// Reads the tasks again and says `words` in a toast with Undo, which
    /// runs `undo` in order.
    pub(super) fn offer_task_undo(
        self: &Rc<Self>,
        words: &str,
        undo: Vec<mailrs_client::tasks::Undo>,
    ) {
        self.tasks.reload();
        let toast = adw::Toast::builder()
            .title(toast_title(words))
            .button_label(gettext("Undo"))
            .timeout(8)
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            let Some(win) = weak.upgrade() else { return };
            let undo = undo.clone();
            let core = Rc::clone(&win.core);
            glib::spawn_future_local(async move {
                let _ = core
                    .write(move |c| mailrs_client::tasks::change::take_back(c, undo))
                    .await;
                win.tasks.reload();
            });
        });
        self.toasts.add_toast(toast);
    }

    /// Ticks a task from its ring in the calendar's Tasks row, with Undo.
    pub(super) fn tick_task_from_calendar(self: &Rc<Self>, id: i64) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let today = chrono::Local::now().date_naive();
            let now = mailrs_sync::now_millis();
            let ticked = this
                .core
                .write(move |c| mailrs_client::tasks::change::tick(c, id, today, now))
                .await;
            if let Ok(Some((_, said))) = ticked {
                this.offer_task_undo(&said.words, said.undo);
            }
        });
    }

    /// Shows one task on the Tasks page, from a reminder.
    pub fn show_task_by_id(self: &Rc<Self>, id: i64) {
        self.show_space(mailrs_client::settings::Space::Tasks);
        self.tasks.show_task(id);
    }

    /// Draws the strip of each open task made from the open conversation
    /// above its first message, and takes them away when there is none. An
    /// answer for a conversation the person has left is dropped.
    pub(super) fn refresh_task_strips(self: &Rc<Self>) {
        let strips = self.conversation.task_strips.clone();
        let band = self.conversation.task_band.clone();
        if !self.settings_with(|s| s.tasks_enabled) {
            band.set_visible(false);
            return;
        }
        let Some((account_id, thread_id)) = self
            .conversation
            .read(|open| (open.account_id, open.thread_id.clone()))
        else {
            band.set_visible(false);
            self.conversation.set_task_added(false);
            return;
        };
        let target = mailrs_domain::Target::thread(account_id, thread_id.clone());
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let key = thread_id.clone();
            let found = this
                .core
                .read(move |c| {
                    Ok((
                        mailrs_store::tasks::for_thread(c, account_id, &key)?,
                        mailrs_store::tasks::lists(c)?,
                    ))
                })
                .await;
            let Ok((tasks, lists)) = found else { return };
            if !this.settings_with(|s| s.tasks_enabled) || !this.conversation.is_showing(&target) {
                return;
            }
            while let Some(child) = strips.first_child() {
                strips.remove(&child);
            }
            let today = chrono::Local::now().date_naive();
            for (task, strip) in mailrs_client::tasks::page::strips(&tasks, &lists, today) {
                strips.append(&crate::ui::tasks::strip(&this.tasks, &this, task, &strip));
            }
            let any = strips.first_child().is_some();
            band.set_visible(any);
            this.conversation.set_task_added(any);
        });
    }

    /// Marks the list rows of conversations that have a task still open.
    pub(super) fn refresh_task_marks(self: &Rc<Self>) {
        if !self.settings_with(|s| s.tasks_enabled) {
            self.list.set_tasked(Default::default());
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let found = this.core.read(mailrs_store::tasks::open_threads).await;
            if let Ok(found) = found
                && this.settings_with(|s| s.tasks_enabled)
            {
                this.list.set_tasked(found.into_iter().collect());
            }
        });
    }

    /// Opens the New Task popover for the newest message of `view`, filled
    /// from what the message says. A bill or a deadline gives its date.
    pub(super) fn add_task_from(self: &Rc<Self>, view: &Rc<ConversationView>) {
        if !self.settings_with(|s| s.tasks_enabled) {
            return;
        }
        let Some((account_id, thread_id, only)) = view.read(|open| {
            (
                open.account_id,
                open.thread_id.clone(),
                open.only_message.clone(),
            )
        }) else {
            return;
        };
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let found = this
                .core
                .read(move |c| FromMail::read(c, account_id, &thread_id, only.as_deref()))
                .await;
            let Ok(Some(from)) = found else { return };
            let anchor = view.add_task_anchor();
            this.tasks.new_task_popover(&anchor, from);
        });
    }

    /// Replies to the conversation just opened, once its bodies have
    /// arrived: the reply needs the newest message's text. It answers
    /// only the conversation it was asked for, and drops the reply when
    /// the person moves to another one.
    fn reply_when_ready(self: &Rc<Self>, account_id: AccountId, thread_id: String) {
        let target = mailrs_domain::Target::thread(account_id, thread_id);
        let weak = Rc::downgrade(self);
        let (looks, seen) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
        glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
            let Some(win) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            looks.set(looks.get() + 1);
            let showing = win.conversation.is_showing(&target);
            let ready = showing
                && win
                    .conversation
                    .find(|open| open.answering(None, false))
                    .is_some();
            let next = reply_wait(looks.get(), showing, seen.get(), ready);
            seen.set(seen.get() || showing);
            match next {
                ReplyWait::Keep => glib::ControlFlow::Continue,
                ReplyWait::Stop => glib::ControlFlow::Break,
                ReplyWait::Reply => {
                    win.reply(&win.conversation, ReplyKind::Reply);
                    glib::ControlFlow::Break
                }
                ReplyWait::GiveUp => {
                    win.toast(&gettext(
                        "The message did not load, so there is nothing to reply to yet",
                    ));
                    glib::ControlFlow::Break
                }
            }
        });
    }

    /// Switches to Mail and opens thread `thread_id` wherever it is filed,
    /// for the calendar's doors into an invitation's mail. An invitation
    /// the person archived, or one older than the list's first page, has
    /// no row in the list, so this opens the conversation the way the
    /// assistant does and leaves the list on the mailbox it showed. The
    /// row is selected only when the list holds it.
    fn open_invitation_mail(self: &Rc<Self>, account_id: AccountId, thread_id: String) {
        self.leave_files();
        self.show_space(mailrs_client::settings::Space::Mail);
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let key = thread_id.clone();
            let found = this
                .core
                .read(move |c| mailrs_store::threads::get_thread(c, account_id, &key))
                .await;
            let summary = match found {
                Ok(Some(summary)) => summary,
                Ok(None) => ThreadSummary {
                    account_id,
                    id: thread_id.clone(),
                    message_count: 1,
                    ..ThreadSummary::default()
                },
                Err(err) => {
                    tracing::warn!(%err, "could not read the invitation's thread");
                    return;
                }
            };
            this.list.select(account_id, &thread_id, None);
            let listed = this
                .list
                .selected_rows()
                .iter()
                .any(|row| row.account_id == account_id && row.id == thread_id);
            if !listed {
                this.list.unselect();
            }
            this.open_thread(summary);
        });
    }

    /// Switches to the calendar and opens one occurrence's popover. A
    /// click on a reminder lands here, and so will Show in Calendar on
    /// an invitation. `start` is that occurrence's own start, not
    /// necessarily the series' first.
    pub(crate) fn show_event(
        &self,
        account_id: AccountId,
        calendar: &str,
        id: &str,
        start: EpochMillis,
    ) {
        let _ = WidgetExt::activate_action(&self.window, "win.show-calendar", None);
        self.calendar.open(account_id, calendar, id, start);
    }

    /// Opens Preferences, on the signature of `signature_of` when given.
    fn show_preferences_for(self: &Rc<Self>, signature_of: Option<String>) {
        self.show_preferences_focus(
            signature_of
                .as_deref()
                .map(super::preferences::Focus::Signature),
        );
    }

    fn show_preferences_focus(self: &Rc<Self>, focus: Option<super::preferences::Focus<'_>>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        // One Preferences at a time. Asked for an account's signature
        // while it is open, it turns to the accounts rather than starting
        // again, which would drop what the person was in the middle of.
        if let Some(open) = self.open_preferences() {
            if focus.is_some() {
                open.set_visible_page_name("accounts");
            }
            return;
        }
        // Preferences puts each account on the pages that apply to it.
        let accounts = mailrs_domain::without_place(&app.accounts());
        let weak = Rc::downgrade(self);
        let dialog = super::preferences::present(
            &app,
            &accounts,
            |id| self.offers(id),
            |id| self.withheld(id),
            move |id| {
                if let Some(win) = weak.upgrade() {
                    win.grant_access(id);
                }
            },
            &self.window,
            focus,
        );
        self.keep_preferences(dialog);
    }

    /// Says the calendar consent went through. An open Preferences fills
    /// that account's Gmail rows again in place, so what the person is
    /// typing, the scroll and the other accounts stay as they are, and the
    /// toast goes on its own overlay where the person is looking.
    fn calendar_connected(self: &Rc<Self>, account: &Account) {
        let said = fill(
            // Translators: {account} is an email address.
            &gettext("The calendar and contacts of {account} are connected."),
            &[("account", &account.email)],
        );
        let refilled =
            super::preferences::google_route::refill(account.id, account, self.offers(account.id));
        match self.open_preferences() {
            Some(open) if refilled => {
                let toast = adw::Toast::new(&said);
                toast.set_use_markup(false);
                open.toasts.add_toast(toast);
            }
            _ => self.toast(&said),
        }
    }

    /// Preferences, when it is open.
    fn open_preferences(&self) -> Option<Rc<super::preferences::dialog::Dialog>> {
        self.preferences.borrow().clone()
    }

    /// Holds `dialog` as the open Preferences until it closes.
    fn keep_preferences(self: &Rc<Self>, dialog: Rc<super::preferences::dialog::Dialog>) {
        let weak = Rc::downgrade(self);
        dialog.window.connect_closed(move |closed| {
            let Some(win) = weak.upgrade() else { return };
            let ours = win
                .preferences
                .borrow()
                .as_ref()
                .is_some_and(|open| &open.window == closed);
            if ours {
                win.preferences.replace(None);
            }
        });
        self.preferences.replace(Some(dialog));
    }

    /// Where a Gmail account reads its mail, as the app last read it.
    fn route_of(&self, id: AccountId) -> Option<mailrs_domain::MailRoute> {
        let app = self.app.upgrade()?;
        app.google_sign_in(id).map(|sign_in| sign_in.route())
    }

    fn show_rules(self: &Rc<Self>, account: Account) {
        let labels = self.labels_of(account.id);
        let (grant, email) = (Rc::downgrade(self), account.email.clone());
        let filing = mailrs_client::offered::Filing::of([self.offers(account.id)]);
        let route = self.route_of(account.id);
        super::rules::present(
            &self.core,
            &account,
            route,
            labels,
            filing,
            &self.window,
            move || {
                if let Some(win) = grant.upgrade() {
                    win.grant(email.clone());
                }
            },
        );
    }

    /// Opens Preferences on one page, such as "assistant".
    fn show_preferences_page(self: &Rc<Self>, page: &str) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if let Some(open) = self.open_preferences() {
            open.set_visible_page_name(page);
            return;
        }
        let accounts = mailrs_domain::without_place(&app.accounts());
        let weak = Rc::downgrade(self);
        let dialog = super::preferences::present_page(
            &app,
            &accounts,
            |id| self.offers(id),
            |id| self.withheld(id),
            move |id| {
                if let Some(win) = weak.upgrade() {
                    win.grant_access(id);
                }
            },
            &self.window,
            page,
        );
        self.keep_preferences(dialog);
    }

    fn show_vacation(self: &Rc<Self>, account: Account) {
        let (grant, saved) = (Rc::downgrade(self), Rc::downgrade(self));
        let email = account.email.clone();
        let route = self.route_of(account.id);
        super::vacation::present(
            &self.core,
            &account,
            route,
            &self.window,
            move || {
                if let Some(win) = grant.upgrade() {
                    win.grant(email.clone());
                }
            },
            move |text| {
                if let Some(win) = saved.upgrade() {
                    win.toast(text);
                }
            },
        );
    }

    /// Adds the open conversation's sender to the VIPs, or takes them off.
    fn toggle_vip(self: &Rc<Self>) {
        let sender = self.conversation.find(|o| o.other_sender().cloned());
        let (Some(sender), Some(app)) = (sender, self.app.upgrade()) else {
            return self.toast(&gettext("Open a message from the person first"));
        };
        let name = sender.name.clone().unwrap_or_default();
        app.change_settings(Change::ToggleVip {
            email: sender.email.clone(),
            name,
        });
        let added = app.settings_with(|s| s.is_vip(&sender.email));
        self.toast(&vip_message(added, sender.display()));
    }

    /// Dresses the window for today's holiday, or strips it: the style
    /// classes that carry the accent, the corner penguin and the empty panes.
    fn dress_season(&self) {
        let settings = self.settings();
        let holiday = super::seasonal::current(&settings.seasonal);
        let motion = settings.seasonal.motion;
        super::seasonal::mark(&self.window, &settings.seasonal);
        self.sidebar.next.corner.set(holiday, motion);
        self.list.set_season(holiday, motion);
        for view in self.views() {
            view.set_season(holiday, motion);
        }
    }

    /// The greeting toast on a holiday's first day, once per holiday and
    /// year. Turn Off switches Seasonal Touches off.
    fn greet_season(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        // After the window has settled, as the mockup's toast rises late.
        glib::timeout_add_local_once(std::time::Duration::from_millis(900), move || {
            let Some(win) = weak.upgrade() else { return };
            let seasonal = win.settings().seasonal;
            let today = super::seasonal::today();
            let Some(holiday) = super::seasonal::current(&seasonal) else {
                return;
            };
            if !seasonal.greeting_due(holiday, today) || !win.window.is_visible() {
                return;
            }
            // It would cover the choices on the first screen. A later start
            // says it.
            if win.stack.visible_child_name().as_deref() != Some("mail") {
                return;
            }
            let Some(app) = win.app.upgrade() else { return };
            if let Some(change) = mailrs_client::seasonal::Seasonal::greeted(holiday, today) {
                app.change_settings(Change::Seasonal(change));
            }
            let toast = super::seasonal::greeting(holiday, win.window.width() < 560, move || {
                app.change_settings(Change::Seasonal(
                    mailrs_client::seasonal::SeasonalChange::Touches(false),
                ));
            });
            win.toasts.add_toast(toast);
        });
    }

    /// Brings what is on screen back in line after a settings change.
    /// `Effects` comes in the order the window wants: the accounts first,
    /// because the rows and the smart mailbox on screen read what it sets.
    fn apply_effect(self: &Rc<Self>, effect: Effect) {
        let settings = self.settings();
        match effect {
            Effect::ListShape => self.listing.change(|screen| Some(screen.list_shape())),
            Effect::PullToRefresh => self.list.set_pull_to_refresh(settings.pull_to_refresh),
            Effect::Bookings => {
                mailrs_client::booking_reader::apply(&settings, self.core.demo);
                crate::ui::thread_row::show_booking_marks(settings.show_booking_cards);
                self.list.rebind();
            }
            Effect::Accounts => self.refresh_accounts(Reload::Yes),
            Effect::RowAppearance => {
                if let Some(app) = self.app.upgrade() {
                    app.logos().set_enabled(settings.show_logos);
                }
                self.reopen_for_photos();
                self.list.set_appearance(
                    settings.preview_lines,
                    settings.list_density,
                    settings.bold_unread,
                    settings.bold_senders,
                    settings.show_avatars,
                    settings.show_protection,
                );
                if settings.preview_lines == mailrs_client::settings::PreviewLines::None {
                    self.listing.previews(Vec::new());
                }
            }
            Effect::Shortcuts => shortcuts::apply(&settings),
            Effect::MailLayout => {
                if let Some(room) = self
                    .nav
                    .ancestor(room::Room::static_type())
                    .and_downcast::<room::Room>()
                {
                    room.rearrange();
                }
            }
            Effect::RowColors => {
                // Rows carry account colours, which come with the accounts
                // read that Effect::Accounts started just before.
                let (list, read) = (Rc::clone(&self.list), self.accounts_read.borrow().clone());
                glib::spawn_future_local(async move {
                    if let Some(read) = read {
                        read.await;
                    }
                    list.rebind();
                });
            }
            Effect::SmartMailboxes => {
                self.listing
                    .change(|screen| screen.smart_saved(&settings.smart_mailboxes));
            }
            Effect::Vips => {
                for view in self.views() {
                    view.set_sender_vip(sender_is_vip(&view, &settings));
                }
            }
            Effect::FollowUps => {
                if !settings.suggest_follow_ups {
                    self.listing.change(OnScreen::follow_ups_off);
                }
                self.refresh_counts();
            }
            Effect::Categories => {
                self.listing
                    .change(|screen| Some(screen.categories_changed()));
            }
            Effect::Assistant => {
                self.assistant.refresh();
                self.offer_summary();
                self.sync_assistant_toggle();
            }
            Effect::Tasks => {
                if !settings.tasks_enabled && self.space() == Space::Tasks {
                    self.show_space(mailrs_client::offered::home_space(&self.accounts()));
                }
                self.sidebar.set_tasks_enabled(settings.tasks_enabled);
                for view in self.views() {
                    view.set_tasks_enabled(settings.tasks_enabled);
                }
                self.follow_gates();
                self.tasks.refresh_badge();
                self.refresh_task_marks();
                self.refresh_task_strips();
            }
            Effect::Toolbar => {
                for view in self.views() {
                    view.set_toolbar(settings.toolbar.as_deref());
                }
            }
            Effect::Seasonal => self.dress_season(),
            Effect::ListNotices => {
                for view in self.views() {
                    view.set_hidden_lists(settings.hidden_list_notices.clone());
                }
            }
            Effect::MessageActions => crate::ui::message_actions::list(&settings.message_actions),
            // The icon in a Mac's menu bar; the tray here has its own setting.
            Effect::MenuBarIcon => {}
            Effect::TextSize => {
                for view in self.views() {
                    view.set_zoom(settings.text_size.zoom());
                }
            }
            Effect::Contacts => {
                if let Some(app) = self.app.upgrade() {
                    self.accounts_for_calendar(&app.accounts());
                }
                self.contacts.reload();
                self.calendar.contacts_changed();
                self.list.photos_changed();
                self.reopen_for_photos();
            }
            // The windows restyle themselves; an open message is a web page,
            // which takes its colours when it is drawn.
            Effect::Theme => {
                for view in self.views() {
                    view.render(false);
                }
            }
            // The app swaps the icon theme; every icon redraws itself.
            Effect::IconStyle => {}
            Effect::Language => self.offer_restart(),
            Effect::Calendar => {
                // The View menu's check follows the Preferences switch.
                if let Some(action) = self
                    .actions
                    .lookup_action("show-declined-events")
                    .and_downcast::<gio::SimpleAction>()
                {
                    action.set_state(&self.settings().show_declined_events.to_variant());
                }
                self.calendar.preferences_changed();
                self.refresh_next_event();
            }
            Effect::Translation => {
                for view in self.views() {
                    self.thread_run(&view).offer_translation_again();
                }
            }
        }
    }

    /// Says that the new language waits for a restart, and offers one.
    /// Nothing on screen changes until then, so the toast stays up and is
    /// plain about it.
    fn offer_restart(self: &Rc<Self>) {
        let toast = adw::Toast::builder()
            .title(gettext(
                "Penguin Mail shows the new language after a restart",
            ))
            .button_label(gettext("Restart"))
            .timeout(0)
            .build();
        let weak = Rc::downgrade(self);
        toast.connect_button_clicked(move |_| {
            if let Some(app) = weak.upgrade().and_then(|window| window.app.upgrade()) {
                app.restart();
            }
        });
        self.toasts.add_toast(toast);
    }

    /// Shows the Keyboard Shortcuts window. Its label line says Move to
    /// folder when every account files mail in folders.
    fn show_shortcuts(&self) {
        let offers: Vec<Offers> = self
            .mail_accounts()
            .iter()
            .map(|a| self.offers(a.id))
            .collect();
        shortcuts::show(Filing::of(offers), &self.window);
    }

    /// Opens Switch to JMAP for `account`, when a look found its session.
    fn switch_to_jmap(self: &Rc<Self>, account: Account) {
        let Some(found) = self.core.offer_of(&account) else {
            return;
        };
        let win = Rc::clone(self);
        let present = async move {
            // The calendar line shows when the account's calendars sign in
            // with the password the token replaces for mail.
            let id = account.id;
            let calendars = win
                .core
                .read(move |c| mailrs_store::services::load(c, id))
                .await
                .is_ok_and(|found| {
                    found.iter().any(|f| {
                        f.confirmed && f.kind == mailrs_store::services::ServiceKind::CalDav
                    })
                });
            let done = Rc::clone(&win);
            crate::ui::switch_jmap::present(
                &win.window,
                Rc::clone(&win.core),
                account,
                found,
                calendars,
                move |switched| {
                    done.switched_to_jmap(switched);
                },
            );
        };
        glib::spawn_future_local(present);
    }

    /// Says the switch went through, with a way to the Rules when it
    /// turned some off, and reads the accounts again.
    fn switched_to_jmap(self: &Rc<Self>, switched: mailrs_sync::switch::Switched) {
        let line =
            mailrs_client::offered::switched_line(&switched.account.email, switched.rules_off);
        let toast = crate::ui::toast(&line);
        toast.set_timeout(if switched.rules_off > 0 { 10 } else { 4 });
        if switched.rules_off > 0 {
            toast.set_button_label(Some(&gettext("Show Rules")));
            toast.set_action_name(Some("win.account-rules"));
            toast.set_action_target_value(Some(&switched.account.id.to_variant()));
        }
        self.toasts.add_toast(toast);
        self.refresh_accounts(Reload::Yes);
    }

    /// The messages a POP3 account's server would not hand over after
    /// three tries, each with the server's words.
    fn show_not_downloading(self: &Rc<Self>, account: Account) {
        let win = Rc::clone(self);
        glib::spawn_future_local(async move {
            let id = account.id;
            let failing = match win
                .core
                .read(move |c| mailrs_store::pop3::failing(c, id))
                .await
            {
                Ok(failing) => failing,
                Err(err) => {
                    return tracing::warn!(account = id, %err, "could not read the messages that will not download");
                }
            };
            let lines = mailrs_client::offered::failing_lines(&failing).join("\n");
            let dialog = adw::AlertDialog::builder()
                .heading(gettext("Messages That Will Not Download"))
                .body(fill(
                    &gettext("Penguin Mail could not download these from {address}'s server. It tries again at each check, except for a message too large to download."),
                    &[("address", &account.email)],
                ))
                .build();
            // The body does not scroll, so a long list goes in its own
            // scrolled area and the dialog stops growing at its height.
            let list = gtk::Label::builder()
                .label(&lines)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .xalign(0.0)
                .halign(gtk::Align::Center)
                .build();
            let scroller = gtk::ScrolledWindow::builder()
                .child(&list)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .propagate_natural_height(true)
                .max_content_height(220)
                .build();
            // The stylesheet evens out the gaps libadwaita leaves above
            // and below the list.
            scroller.add_css_class("failing-list");
            dialog.set_extra_child(Some(&scroller));
            dialog.add_responses(&[("close", &gettext("Close"))]);
            dialog.set_close_response("close");
            dialog.present(Some(&win.window));
        });
    }

    fn show_about(self: &Rc<Self>) {
        // One About at a time: a second press finds it open already.
        if self.about.borrow().is_some() {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let page = mailrs_client::about::page(
            crate::ui::about::OS_NAME,
            &self.core.store_path,
            &self.accounts(),
        );
        let season = super::seasonal::current(&self.settings().seasonal);
        let about = crate::ui::about::About::new(app.can_update(), &page, season);
        if let Some(state) = app.update_state() {
            about.show_update(&state);
        }
        let weak = Rc::downgrade(self);
        about.dialog.connect_closed(move |_| {
            if let Some(win) = weak.upgrade() {
                win.about.replace(None);
            }
        });
        about.dialog.present(Some(&self.window));
        self.about.replace(Some(about));
    }
}

/// The main window and one conversation view, as a press changes them.
struct Pressing {
    mailbox: Mailbox,
    window: Rc<MainWindow>,
    view: Rc<ConversationView>,
}

impl PressEffects for Pressing {
    fn prepare_trash(
        &self,
        targets: Vec<Target>,
        from: MovedFrom,
    ) -> mailrs_client::wanted::Answer<'_, Option<MovedFrom>> {
        Box::pin(self.prepare_smart_trash(targets, from))
    }

    fn move_on(&self) {
        self.window.move_on(&self.view);
    }

    fn confirm(&self, question: Question) -> mailrs_client::wanted::Answer<'_, bool> {
        let asked = confirm(
            &question.heading,
            &question.body,
            &question.verb,
            Tone::Destructive,
        );
        // The question belongs over the window it was asked in, which for
        // a detached conversation is not the main one.
        let parent = self.window.parent_of(&self.view);
        Box::pin(async move { asked.ask(&parent).await })
    }

    fn act(
        &self,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        words: Option<String>,
        from: MovedFrom,
    ) {
        // A colour picked here becomes the one the flag button uses next.
        if let MailAction::Flag(Some(color)) = action
            && let Some(app) = self.window.app.upgrade()
        {
            app.change_settings(Change::FlagColor(color));
        }
        self.window
            .perform_from(targets, action, history, words, from);
    }

    fn erase(&self, targets: Vec<Target>) {
        self.window.delete_forever(&self.view, targets);
    }

    fn cancel(&self, cancel: triage::Cancel, targets: Vec<Target>) {
        match cancel {
            triage::Cancel::Scheduled => self.window.cancel_scheduled(&self.view, targets),
            triage::Cancel::Queued => self.window.drop_queued(&self.view),
            // The plan runs these two as mail actions.
            triage::Cancel::Reminder | triage::Cancel::FollowUp => {}
        }
    }

    fn toast(&self, text: String) {
        self.window.toast(&text);
    }
}

/// The main window as a reply from a notification waits on it.
struct Replying(Rc<MainWindow>);

impl mailrs_client::wanted::Screen for Replying {
    fn is_showing(&self, target: &Target) -> bool {
        self.0.conversation.is_showing(target)
    }
}

impl reveal::Waiting for Replying {
    fn target(&self) -> Option<Target> {
        self.0.conversation.read(OpenThread::target)
    }

    fn quotable(&self) -> bool {
        self.0
            .conversation
            .read(OpenThread::quotable)
            .unwrap_or(false)
    }

    fn sleep(&self, step: std::time::Duration) -> mailrs_client::wanted::Answer<'_, ()> {
        Box::pin(glib::timeout_future(step))
    }

    fn reply(&self) {
        self.0.reply(&self.0.conversation, ReplyKind::Reply);
    }

    fn toast(&self, text: String) {
        self.0.toast(&text);
    }
}

/// The main window as the app's unread counts see it: the mailboxes its
/// sidebar shows, and where each count goes.
struct ShownCounts(Weak<MainWindow>);

impl mailrs_client::unread::Shows for ShownCounts {
    fn wanted(&self) -> Option<mailrs_client::unread::Wanted> {
        let window = self.0.upgrade()?;
        Some(mailrs_client::unread::Wanted {
            mailboxes: window.sidebar.mailboxes(),
            shown: window.shown(),
            view: window.view(),
        })
    }

    fn show(&self, counted: &Counted) {
        if let Some(window) = self.0.upgrade() {
            window.show_counts(counted);
        }
    }
}

/// Whether the newest sender in `view` who is not the user is a VIP.
fn sender_is_vip(view: &ConversationView, settings: &Settings) -> bool {
    view.read(|o| o.other_sender().is_some_and(|a| settings.is_vip(&a.email)))
        .unwrap_or(false)
}

/// The account and mailbox id to keep in step once `mailbox` lands on
/// screen: a folder on an account whose mail sits in one mailbox at a
/// time, since its window otherwise fills only as far as a listing has
/// asked. A label account keeps every label in step already, and no
/// other kind of mailbox names a server mailbox to follow, so both give
/// `None`.
fn follows(mailbox: &Mailbox, offers: Offers) -> Option<(AccountId, String)> {
    match mailbox {
        Mailbox::Label {
            account_id,
            label_id,
            ..
        } if !offers.labels => Some((*account_id, label_id.clone())),
        _ => None,
    }
}

/// Whether the panel is still sliding out, or open: the content has not
/// yet got the split's whole width. A pane the content leaves less than
/// its minimum has nothing left to ease out of, so it counts as gone.
fn panel_in_view(split: &adw::OverlaySplitView) -> bool {
    let Some(page) = split.sidebar().filter(|page| page.is_mapped()) else {
        return false;
    };
    page.width() >= page.measure(gtk::Orientation::Horizontal, -1).0
        && split
            .content()
            .is_some_and(|content| content.width() < split.width())
}

/// Wraps the assistant's split view in a [`room::Room`] that folds the
/// mailboxes and lays the assistant over the space as the window's width
/// requires, from what `needs` measures.
fn arranged_room(
    split: &adw::OverlaySplitView,
    assistant_split: &adw::OverlaySplitView,
    above: &Rc<above::Above>,
    conversation: &Rc<ConversationView>,
    needs: impl Fn() -> room::Needs + 'static,
) -> room::Room {
    // The panel eases out beside the space when closed, and goes over it
    // only once it is out of sight: until then it counts as open, so the
    // content keeps its room and the pane is never squeezed.
    let closing = Rc::new(Cell::new(false));
    assistant_split.connect_show_sidebar_notify({
        let closing = Rc::clone(&closing);
        move |split| {
            if split.shows_sidebar() || split.is_collapsed() {
                closing.set(false);
                return;
            }
            closing.set(true);
            let closing = Rc::clone(&closing);
            split.add_tick_callback(move |split, _| {
                if !closing.get() {
                    return glib::ControlFlow::Break;
                }
                if !panel_in_view(split) {
                    closing.set(false);
                    if let Some(room) = split.parent().and_downcast::<room::Room>() {
                        room.rearrange();
                    }
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }
    });
    let open = assistant_split.downgrade();
    let still_closing = Rc::clone(&closing);
    let decide = move |width: i32, height: i32| {
        let panel_open = open.upgrade().is_some_and(|s| s.shows_sidebar()) || still_closing.get();
        room::arrange(width, height, panel_open, needs())
    };
    let (split_weak, assistant_weak) = (split.downgrade(), assistant_split.downgrade());
    let above = Rc::downgrade(above);
    let conversation = Rc::downgrade(conversation);
    let apply = move |arranged: room::Arrangement| {
        if let (Some(above), Some(view)) = (above.upgrade(), conversation.upgrade()) {
            // The pages go back to the split view before it folds, so it
            // knows whether to show the message.
            let open = view.read(|_| ()).is_some() || view.loading_target().is_some();
            if !arranged.stacked {
                above.set_stacked(false, open);
            }
            above.nav().set_collapsed(arranged.columns_fold);
            if arranged.stacked {
                above.set_stacked(true, open);
            }
            view.set_stacked(arranged.stacked);
        }
        // After the columns: folded, the bar also has a Back button to fit.
        if let Some(conversation) = conversation.upgrade() {
            conversation.set_compact(arranged.bar_compact);
        }
        if let Some(split) = split_weak.upgrade()
            && split.is_collapsed() != arranged.mailboxes_fold
        {
            split.set_collapsed(arranged.mailboxes_fold);
            split.set_show_sidebar(!arranged.mailboxes_fold);
        }
        if let Some(assistant) = assistant_weak.upgrade() {
            let width = f64::from(arranged.panel_width);
            assistant.set_max_sidebar_width(width.max(assistant.min_sidebar_width()));
            assistant.set_min_sidebar_width(width);
            assistant.set_max_sidebar_width(width);
            assistant.set_collapsed(arranged.panel_overlays);
        }
    };
    room::Room::new(assistant_split, decide, apply)
}

/// What a reply waiting for its conversation does at one look.
#[derive(Debug, PartialEq, Eq)]
enum ReplyWait {
    Keep,
    Reply,
    /// The person moved to another conversation: the reply is not theirs to get.
    Stop,
    GiveUp,
}

/// `looks` counts looks so far; `seen` is whether the conversation was
/// on screen at an earlier look.
fn reply_wait(looks: u32, showing: bool, seen: bool, ready: bool) -> ReplyWait {
    match (showing, seen) {
        (false, true) => ReplyWait::Stop,
        (true, _) if ready => ReplyWait::Reply,
        _ if looks >= 20 => ReplyWait::GiveUp,
        _ => ReplyWait::Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_waits_for_its_own_conversation_and_drops_when_the_reader_leaves() {
        // Another conversation is open and ready: this reply is not for it.
        assert_eq!(reply_wait(1, false, false, false), ReplyWait::Keep);
        assert_eq!(reply_wait(2, true, false, true), ReplyWait::Reply);
        assert_eq!(reply_wait(3, false, true, false), ReplyWait::Stop);
        assert_eq!(reply_wait(20, true, true, false), ReplyWait::GiveUp);
    }

    #[test]
    fn a_folder_on_a_folder_account_is_followed_when_opened() {
        let work = Mailbox::Label {
            account_id: 7,
            label_id: "Work".into(),
            name: "Work".into(),
        };
        assert_eq!(
            follows(
                &work,
                Offers {
                    labels: false,
                    ..Offers::EVERYTHING
                }
            ),
            Some((7, "Work".to_string()))
        );
    }

    #[test]
    fn a_label_on_a_gmail_account_is_not_followed() {
        let work = Mailbox::Label {
            account_id: 7,
            label_id: "Label_1".into(),
            name: "Work".into(),
        };
        assert_eq!(follows(&work, Offers::EVERYTHING), None);
    }

    #[test]
    fn a_mailbox_that_names_no_server_mailbox_is_never_followed() {
        let offers = Offers {
            labels: false,
            ..Offers::EVERYTHING
        };
        let standard = Mailbox::Standard {
            account_id: 1,
            which: super::super::Standard::Inbox,
        };
        let unified = Mailbox::Unified(super::super::Standard::Inbox);
        let smart = Mailbox::Smart(mailrs_domain::SmartMailbox {
            trash_sent_without_asking: false,
            unread_count: Default::default(),
            id: "smart-1".into(),
            name: "Big mail".into(),
            account: None,
            match_all: true,
            conditions: Vec::new(),
        });
        for mailbox in [&standard, &unified, &smart] {
            assert_eq!(follows(mailbox, offers), None, "{mailbox:?}");
        }
    }

    #[test]
    fn a_toast_shows_an_ampersand_in_a_label_name_as_written() {
        assert_eq!(toast_title("Moved to R&D"), "Moved to R&amp;D");
        assert_eq!(toast_title("Archived"), "Archived");
    }
}
