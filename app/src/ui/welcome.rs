//! The first-run page: the band and the provider tiles across the empty
//! window, to add the first account. A tile opens Add Account on its
//! step: the browser sign-in for Google and Microsoft, the address for
//! the rest.

use adw::prelude::*;

use crate::ui::add_account::{browser_legend, by_hand_list, icon_row, tiles};
use crate::ui::post_band::PostBand;
use mailrs_client::add_account::post::{Band, Tile};
use mailrs_domain::translate::gettext;

/// The band's height across the window, with the art at 1.25 times its
/// size in the dialog.
const BAND: i32 = 250;
const SCALE: f32 = 1.25;

/// Offers to add the first account from one of the tiles, or from the
/// row to type a server's settings, which runs `on_by_hand`. Under the
/// tiles sits the same legend for the globe as in Add Account.
/// `microsoft` is whether the build can sign in to Microsoft, whose tile
/// shows only then.
pub fn first_account_page(
    microsoft: bool,
    on_tile: impl Fn(Tile) + 'static,
    on_by_hand: impl Fn() + 'static,
    on_exchange: impl Fn() + 'static,
    on_calendar: impl Fn() + 'static,
    on_import: impl Fn() + 'static,
) -> gtk::Widget {
    let band = PostBand::new(BAND, SCALE);
    band.show(Band::Idle, None, None);
    let words = mailrs_client::add_account::pages::welcome(microsoft);
    let title = gtk::Label::builder()
        .label(&words.title)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .accessible_role(gtk::AccessibleRole::Heading)
        .css_classes(["post-first-title"])
        .build();
    let lede = gtk::Label::builder()
        .label(&words.lede)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["post-first-lede"])
        .build();
    let grid = tiles(136, microsoft);
    let on_tile = std::rc::Rc::new(on_tile);
    for (tile, button, _) in &grid.buttons {
        let (tile, on_tile) = (*tile, std::rc::Rc::clone(&on_tile));
        button.connect_clicked(move |_| on_tile(tile));
    }
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["post-first"])
        .build();
    column.append(&band.widget);
    column.append(&title);
    column.append(&lede);
    column.append(&grid.grid);
    // The legend and the row sit in a centred column as wide as two tiles,
    // the narrowest the grid gets, as on the dialog's first page.
    let below = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .width_request(300)
        .css_classes(["post-first-below"])
        .build();
    let legend = browser_legend();
    legend.set_halign(gtk::Align::Center);
    below.append(&legend);
    below.append(&gtk::Separator::builder().css_classes(["post-rule"]).build());
    let (list, by_hand, exchange, calendar) = by_hand_list();
    by_hand.connect_activated(move |_| on_by_hand());
    exchange.connect_activated(move |_| on_exchange());
    calendar.connect_activated(move |_| on_calendar());
    let import = icon_row(
        "document-open-symbolic",
        &gettext("Import mail"),
        &gettext("Bring your old mail from another app"),
        true,
    );
    import.add_css_class("post-by-hand");
    import.connect_activated(move |_| on_import());
    list.append(&import);
    below.append(&list);
    column.append(&below);
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&column)
        .vexpand(true)
        .build();
    let header = adw::HeaderBar::builder()
        .title_widget(&gtk::Label::new(None))
        .css_classes(["post-band-header"])
        .build();
    let toolbar = adw::ToolbarView::builder()
        .extend_content_to_top_edge(true)
        .top_bar_style(adw::ToolbarStyle::Flat)
        .content(&scroller)
        .build();
    toolbar.add_top_bar(&header);
    toolbar.upcast()
}
