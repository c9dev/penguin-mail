//! The review dialog for a server certificate the system does not trust.
//! The facts sit in a list the person can read and select, with the
//! fingerprint in a monospace face. Cancel is the default answer.

use adw::glib;
use adw::prelude::*;
use mailrs_domain::translate::gettext;
use mailrs_tls::CertIssue;

use super::confirm::{Tone, confirm};
use mailrs_client::certificate::{Review, review};

/// A date as the person's locale writes it.
fn date(secs: i64) -> String {
    glib::DateTime::from_unix_utc(secs)
        .ok()
        .and_then(|when| when.format("%x").ok())
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// The rows of `review` as a list that keeps its width on a phone.
fn facts(review: &Review) -> gtk::Widget {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for (label, value, fingerprint) in &review.rows {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(label))
            .subtitle(glib::markup_escape_text(value))
            .subtitle_selectable(true)
            .subtitle_lines(0)
            .css_classes(["property"])
            .build();
        if *fingerprint {
            row.add_css_class("monospace");
        }
        list.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .child(&list)
        .build();
    scroll.upcast()
}

/// Asks over `parent` whether to accept `issue`. True when the person
/// chose Accept This Certificate.
pub async fn ask(parent: &impl IsA<gtk::Widget>, issue: &CertIssue) -> bool {
    let shown = review(issue, date);
    confirm(
        &shown.heading,
        &shown.body,
        &gettext("Accept This Certificate"),
        Tone::Destructive,
    )
    .extra_child(&facts(&shown))
    .ask(parent)
    .await
}
