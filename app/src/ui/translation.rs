//! The translation card: what language a message arrived in, where its
//! words would go to be translated, and the button that sends them.
//!
//! It takes the event card's shape and sits directly above the message,
//! under the protection card. Nothing is sent until the button is
//! pressed, so the card says beforehand which model reads the message and
//! whether that model is on this computer.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;

use mailrs_client::open_thread::run::Card;
use mailrs_client::open_thread::translation_card;
use mailrs_domain::translate::gettext;

pub struct TranslationCard {
    pub widget: adw::BreakpointBin,
    title: gtk::Label,
    detail: gtk::Label,
    button: gtk::Button,
    /// Never Translate, for the language on the card.
    never: gtk::Button,
    /// The language the card offers to translate from, while it names one.
    from: Cell<Option<&'static str>>,
}

impl TranslationCard {
    /// `on_press` is the button: it translates the message, or turns the
    /// translation over once there is one. The window knows which.
    /// `on_never` hears the code of a language the person never wants
    /// translated.
    pub fn new(
        on_press: impl Fn() + 'static,
        on_never: impl Fn(&'static str) + 'static,
    ) -> Rc<TranslationCard> {
        let icon = gtk::Image::builder()
            .icon_name("preferences-desktop-locale-symbolic")
            .valign(gtk::Align::Start)
            .build();
        let line = |classes: &[&str]| {
            gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(classes.to_vec())
                .build()
        };
        let title = line(&["heading"]);
        let detail = line(&["dim-label", "caption"]);
        let lines = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        lines.append(&title);
        lines.append(&detail);

        let button = gtk::Button::builder()
            .label(gettext("Translate"))
            .valign(gtk::Align::Center)
            .build();
        button.connect_clicked(move |_| on_press());
        let never = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .visible(false)
            .build();

        let inside = gtk::Box::builder()
            .spacing(12)
            .css_classes(["card", "translation-card"])
            .build();
        inside.append(&icon);
        inside.append(&lines);
        inside.append(&never);
        inside.append(&button);

        let widget = super::page_column(&inside, "translation-area");

        let card = Rc::new(TranslationCard {
            widget,
            title,
            detail,
            button,
            never,
            from: Cell::new(None),
        });
        let weak = Rc::downgrade(&card);
        card.never.connect_clicked(move |_| {
            if let Some(code) = weak.upgrade().and_then(|card| card.from.get()) {
                on_never(code);
            }
        });
        card
    }

    /// Draws `card` with the words `client` gives it, or hides the card.
    pub fn show(&self, card: &Card) {
        let Some(words) = translation_card::words(card) else {
            return self.hide();
        };
        if let Some(title) = &words.title {
            self.title.set_text(title);
        }
        self.say(&words.line, words.problem);
        self.from
            .set(words.never.as_ref().map(|never| never.language));
        if let Some(never) = &words.never {
            self.never.set_label(&never.title);
        }
        self.never.set_visible(words.never.is_some());
        self.button.set_label(&words.button);
        self.button.set_sensitive(words.enabled);
        self.widget.set_visible(true);
    }

    pub fn hide(&self) {
        self.widget.set_visible(false);
    }

    /// The line under the title. An empty one takes its own room back.
    fn say(&self, text: &str, problem: bool) {
        self.detail.set_text(text);
        self.detail.set_visible(!text.is_empty());
        match problem {
            true => self.detail.add_css_class("error"),
            false => self.detail.remove_css_class("error"),
        }
    }
}
