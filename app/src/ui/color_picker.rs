//! An inline colour picker: a saturation and brightness square, a hue
//! strip, an opacity strip, a hex entry, R, G, B and A fields, and on
//! Linux an eyedropper that asks the desktop's screenshot portal. Every
//! input follows the others. Colours go in and out as `#rrggbb`, or
//! `#rrggbbaa` below full opacity.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use mailrs_domain::translate::{fill, gettext};

use crate::theme::color;

/// Hue in degrees, saturation, value and alpha, each of the last three 0 to 1.
type Hsva = [f64; 4];

fn to_rgb([h, s, v, _]: Hsva) -> [f64; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

/// The hue of `rgb`, or `fallback` for a grey, which has none.
fn from_rgb([r, g, b]: [f64; 3], alpha: f64, fallback: f64) -> Hsva {
    let max = r.max(g).max(b);
    let delta = max - r.min(g).min(b);
    let hue = if delta == 0.0 {
        fallback
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    [hue, if max == 0.0 { 0.0 } else { delta / max }, max, alpha]
}

fn to_hex(hsva: Hsva) -> String {
    let [r, g, b] = to_rgb(hsva).map(|c| (c * 255.0).round() as u8);
    let a = (hsva[3] * 255.0).round() as u8;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn from_hex(hex: &str, hue: f64) -> Option<Hsva> {
    let hex = color::parse(hex)?;
    let [r, g, b] = color::channels(&hex).map(|c| c / 255.0);
    Some(from_rgb([r, g, b], color::alpha(&hex), hue))
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// Set from code: the owner is not told.
    Outside,
    /// A drag or a key on a drawn control: every input is rewritten.
    Drawn,
    Hex,
    Spin,
}

struct Widgets {
    square: gtk::DrawingArea,
    hue: gtk::DrawingArea,
    opacity: gtk::DrawingArea,
    entry: gtk::Entry,
    spins: [gtk::SpinButton; 4],
}

type Changed = Box<dyn Fn(&str)>;

struct Inner {
    hsva: Cell<Hsva>,
    widgets: RefCell<Option<Widgets>>,
    changed: RefCell<Option<Changed>>,
    syncing: Cell<bool>,
}

pub struct ColorPicker {
    pub widget: gtk::Box,
    inner: Rc<Inner>,
}

fn checker(cr: &gtk::cairo::Context, w: f64, h: f64) {
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.rectangle(0.0, 0.0, w, h);
    let _ = cr.fill();
    cr.set_source_rgb(0.8, 0.8, 0.8);
    let size = 6.0;
    let mut y = 0.0;
    let mut row = 0;
    while y < h {
        let mut x = if row % 2 == 0 { 0.0 } else { size };
        while x < w {
            cr.rectangle(x, y, size, size);
            x += size * 2.0;
        }
        y += size;
        row += 1;
    }
    let _ = cr.fill();
}

/// A colour chip on a checkerboard, so a translucent colour reads as one.
pub fn swatch(cr: &gtk::cairo::Context, w: f64, h: f64, hex: &str) {
    rounded_clip(cr, w, h, 6.0);
    checker(cr, w, h);
    let [r, g, b] = color::channels(hex).map(|c| c / 255.0);
    cr.set_source_rgba(r, g, b, color::alpha(hex));
    let _ = cr.paint();
}

fn rounded_clip(cr: &gtk::cairo::Context, w: f64, h: f64, r: f64) {
    let pi = std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(w - r, r, r, -pi / 2.0, 0.0);
    cr.arc(w - r, h - r, r, 0.0, pi / 2.0);
    cr.arc(r, h - r, r, pi / 2.0, pi);
    cr.arc(r, r, r, pi, 1.5 * pi);
    cr.close_path();
    cr.clip();
}

fn marker(cr: &gtk::cairo::Context, x: f64, y: f64) {
    let pi2 = 2.0 * std::f64::consts::PI;
    cr.set_line_width(3.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.5);
    cr.arc(x, y, 7.0, 0.0, pi2);
    let _ = cr.stroke();
    cr.set_line_width(2.0);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.arc(x, y, 7.0, 0.0, pi2);
    let _ = cr.stroke();
}

impl Inner {
    /// Takes a new colour, shows it in every input but `from`, and tells
    /// the owner unless it came from outside.
    fn set(&self, hsva: Hsva, from: Source) {
        self.hsva.set(hsva);
        self.syncing.set(true);
        if let Some(w) = self.widgets.borrow().as_ref() {
            let hex = to_hex(hsva);
            let [r, g, b] = to_rgb(hsva).map(|c| (c * 255.0).round());
            for area in [&w.square, &w.hue, &w.opacity] {
                area.queue_draw();
            }
            if from != Source::Hex {
                w.entry.set_text(&hex);
                w.entry.remove_css_class("error");
            }
            if from != Source::Spin {
                for (spin, value) in w.spins.iter().zip([r, g, b, (hsva[3] * 100.0).round()]) {
                    spin.set_value(value);
                }
            }
            describe(w, hsva);
        }
        self.syncing.set(false);
        if from != Source::Outside
            && let Some(changed) = self.changed.borrow().as_ref()
        {
            changed(&to_hex(hsva));
        }
    }
}

/// The accessible values of the three drawn controls.
fn describe(w: &Widgets, [h, s, v, a]: Hsva) {
    use gtk::accessible::Property;
    w.square.update_property(&[
        Property::ValueNow(s * 100.0),
        Property::ValueText(&fill(
            &gettext("Saturation {saturation} %, brightness {brightness} %"),
            &[
                ("saturation", &format!("{:.0}", s * 100.0)),
                ("brightness", &format!("{:.0}", v * 100.0)),
            ],
        )),
    ]);
    w.hue.update_property(&[
        Property::ValueNow(h),
        Property::ValueText(&fill(
            &gettext("Hue {degrees}°"),
            &[("degrees", &format!("{h:.0}"))],
        )),
    ]);
    w.opacity.update_property(&[
        Property::ValueNow(a * 100.0),
        Property::ValueText(&fill(
            &gettext("Opacity {percent} %"),
            &[("percent", &format!("{:.0}", a * 100.0))],
        )),
    ]);
}

/// A drawn, draggable, keyboard-operable control. `read` and `write` get
/// the control's position on its axes, 0 to 1 each; `step` is how far one
/// arrow press moves along an axis.
fn control(
    inner: &Rc<Inner>,
    name: &str,
    size: (i32, i32),
    draw: impl Fn(&gtk::cairo::Context, f64, f64, Hsva) + 'static,
    write: impl Fn(Hsva, f64, f64) -> Hsva + 'static,
    nudge: impl Fn(Hsva, gdk::Key, f64) -> Option<Hsva> + 'static,
    max: f64,
) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(size.0)
        .content_height(size.1)
        .hexpand(true)
        .focusable(true)
        .accessible_role(gtk::AccessibleRole::Slider)
        .css_classes(["picker-area"])
        .build();
    super::name(&area, name);
    area.update_property(&[
        gtk::accessible::Property::ValueMin(0.0),
        gtk::accessible::Property::ValueMax(max),
    ]);
    let weak = Rc::downgrade(inner);
    area.set_draw_func({
        let weak = weak.clone();
        move |_, cr, w, h| {
            if let Some(inner) = weak.upgrade() {
                draw(cr, f64::from(w), f64::from(h), inner.hsva.get());
            }
        }
    });
    let write = Rc::new(write);
    let start = Rc::new(Cell::new((0.0, 0.0)));
    let drag = gtk::GestureDrag::new();
    let apply = {
        let (weak, write, area) = (weak.clone(), Rc::clone(&write), area.clone());
        move |x: f64, y: f64| {
            if let Some(inner) = weak.upgrade() {
                let (w, h) = (
                    f64::from(area.width()).max(1.0),
                    f64::from(area.height()).max(1.0),
                );
                let next = write(
                    inner.hsva.get(),
                    (x / w).clamp(0.0, 1.0),
                    (y / h).clamp(0.0, 1.0),
                );
                inner.set(next, Source::Drawn);
            }
        }
    };
    let (begin_start, begin_apply, area_focus) = (Rc::clone(&start), apply.clone(), area.clone());
    drag.connect_drag_begin(move |_, x, y| {
        begin_start.set((x, y));
        area_focus.grab_focus();
        begin_apply(x, y);
    });
    let update_start = Rc::clone(&start);
    drag.connect_drag_update(move |_, dx, dy| {
        let (x, y) = update_start.get();
        apply(x + dx, y + dy);
    });
    area.add_controller(drag);
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, state| {
        let Some(inner) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let big = if state.contains(gdk::ModifierType::SHIFT_MASK) {
            10.0
        } else {
            1.0
        };
        match nudge(inner.hsva.get(), key, big) {
            Some(next) => {
                inner.set(next, Source::Drawn);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    });
    area.add_controller(keys);
    area
}

impl ColorPicker {
    /// A picker showing `start`. `changed` runs with each new colour the
    /// person picks, never for [`ColorPicker::set_color`].
    pub fn new(start: &str, changed: impl Fn(&str) + 'static) -> Rc<Self> {
        let hsva = from_hex(start, 0.0).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let inner = Rc::new(Inner {
            hsva: Cell::new(hsva),
            widgets: RefCell::new(None),
            changed: RefCell::new(Some(Box::new(changed))),
            syncing: Cell::new(false),
        });
        let square = control(
            &inner,
            &gettext("Saturation and brightness"),
            (240, 180),
            |cr, w, h, [hue, s, v, _]| {
                rounded_clip(cr, w, h, 8.0);
                let [r, g, b] = to_rgb([hue, 1.0, 1.0, 1.0]);
                cr.set_source_rgb(r, g, b);
                let _ = cr.paint();
                let across = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
                across.add_color_stop_rgba(0.0, 1.0, 1.0, 1.0, 1.0);
                across.add_color_stop_rgba(1.0, 1.0, 1.0, 1.0, 0.0);
                let _ = cr.set_source(&across);
                let _ = cr.paint();
                let down = gtk::cairo::LinearGradient::new(0.0, 0.0, 0.0, h);
                down.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.0);
                down.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 1.0);
                let _ = cr.set_source(&down);
                let _ = cr.paint();
                cr.reset_clip();
                marker(cr, s * w, (1.0 - v) * h);
            },
            |[h, _, _, a], x, y| [h, x, 1.0 - y, a],
            |[h, s, v, a], key, big| {
                let step = 0.01 * big;
                match key {
                    gdk::Key::Left => Some([h, (s - step).max(0.0), v, a]),
                    gdk::Key::Right => Some([h, (s + step).min(1.0), v, a]),
                    gdk::Key::Up => Some([h, s, (v + step).min(1.0), a]),
                    gdk::Key::Down => Some([h, s, (v - step).max(0.0), a]),
                    _ => None,
                }
            },
            100.0,
        );
        let hue = control(
            &inner,
            &gettext("Hue"),
            (240, 20),
            |cr, w, h, [hue, ..]| {
                rounded_clip(cr, w, h, h / 2.0);
                let g = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
                for i in 0..=6 {
                    let [r, gr, b] = to_rgb([f64::from(i) * 60.0, 1.0, 1.0, 1.0]);
                    g.add_color_stop_rgb(f64::from(i) / 6.0, r, gr, b);
                }
                let _ = cr.set_source(&g);
                let _ = cr.paint();
                cr.reset_clip();
                marker(cr, (hue / 360.0).clamp(0.0, 1.0) * w, h / 2.0);
            },
            |[_, s, v, a], x, _| [x * 360.0, s, v, a],
            |[h, s, v, a], key, big| match key {
                gdk::Key::Left | gdk::Key::Down => Some([(h - big).max(0.0), s, v, a]),
                gdk::Key::Right | gdk::Key::Up => Some([(h + big).min(360.0), s, v, a]),
                _ => None,
            },
            360.0,
        );
        let opacity = control(
            &inner,
            &gettext("Opacity"),
            (240, 20),
            |cr, w, h, hsva| {
                rounded_clip(cr, w, h, h / 2.0);
                checker(cr, w, h);
                let [r, g, b] = to_rgb(hsva);
                let gr = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
                gr.add_color_stop_rgba(0.0, r, g, b, 0.0);
                gr.add_color_stop_rgba(1.0, r, g, b, 1.0);
                let _ = cr.set_source(&gr);
                let _ = cr.paint();
                cr.reset_clip();
                marker(cr, hsva[3].clamp(0.0, 1.0) * w, h / 2.0);
            },
            |[h, s, v, _], x, _| [h, s, v, x],
            |[h, s, v, a], key, big| match key {
                gdk::Key::Left | gdk::Key::Down => Some([h, s, v, (a - 0.01 * big).max(0.0)]),
                gdk::Key::Right | gdk::Key::Up => Some([h, s, v, (a + 0.01 * big).min(1.0)]),
                _ => None,
            },
            100.0,
        );
        let entry = gtk::Entry::builder()
            .max_width_chars(12)
            .width_chars(11)
            .valign(gtk::Align::Center)
            .build();
        super::name(&entry, &gettext("Hex color"));
        let spins: [gtk::SpinButton; 4] = std::array::from_fn(|i| {
            let max = if i == 3 { 100.0 } else { 255.0 };
            let spin = gtk::SpinButton::with_range(0.0, max, 1.0);
            spin.set_width_chars(3);
            spin.set_valign(gtk::Align::Center);
            super::name(
                &spin,
                &[
                    gettext("Red"),
                    gettext("Green"),
                    gettext("Blue"),
                    gettext("Opacity"),
                ][i],
            );
            spin
        });
        let fields = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .build();
        fields.append(&entry);
        for (spin, letter) in spins.iter().zip(["R", "G", "B", "A"]) {
            let pair = gtk::Box::builder().spacing(4).build();
            pair.append(
                &gtk::Label::builder()
                    .label(letter)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
            pair.append(spin);
            fields.append(&pair);
        }
        #[cfg(target_os = "linux")]
        fields.append(&eyedropper(&inner));
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .build();
        for part in [
            square.upcast_ref::<gtk::Widget>(),
            hue.upcast_ref(),
            opacity.upcast_ref(),
            fields.upcast_ref(),
        ] {
            widget.append(part);
        }
        *inner.widgets.borrow_mut() = Some(Widgets {
            square: square.clone(),
            hue: hue.clone(),
            opacity: opacity.clone(),
            entry: entry.clone(),
            spins: spins.clone(),
        });

        let weak = Rc::downgrade(&inner);
        entry.connect_changed({
            let weak = weak.clone();
            move |entry| {
                let Some(inner) = weak.upgrade().filter(|i| !i.syncing.get()) else {
                    return;
                };
                match from_hex(&entry.text(), inner.hsva.get()[0]) {
                    Some(next) => {
                        entry.remove_css_class("error");
                        inner.set(next, Source::Hex);
                    }
                    None => entry.add_css_class("error"),
                }
            }
        });
        // Leaving the entry writes the colour back in its plain form.
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave({
            let (weak, entry) = (weak.clone(), entry.clone());
            move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.syncing.set(true);
                    entry.set_text(&to_hex(inner.hsva.get()));
                    entry.remove_css_class("error");
                    inner.syncing.set(false);
                }
            }
        });
        entry.add_controller(focus);
        for spin in &spins {
            let (weak, spins) = (weak.clone(), spins.clone());
            spin.connect_value_changed(move |_| {
                let Some(inner) = weak.upgrade().filter(|i| !i.syncing.get()) else {
                    return;
                };
                let rgb = [0, 1, 2].map(|i| spins[i].value() / 255.0);
                let next = from_rgb(rgb, spins[3].value() / 100.0, inner.hsva.get()[0]);
                inner.set(next, Source::Spin);
            });
        }
        let picker = Rc::new(ColorPicker {
            widget,
            inner: Rc::clone(&inner),
        });
        inner.set(hsva, Source::Outside);
        // Closures hold the state and the state holds the widgets; letting go
        // of the widgets when the picker is destroyed ends that loop.
        picker.widget.connect_destroy(move |_| {
            inner.widgets.take();
            inner.changed.take();
        });
        picker
    }

    /// Shows `hex` without telling the owner.
    pub fn set_color(&self, hex: &str) {
        if let Some(next) = from_hex(hex, self.inner.hsva.get()[0]) {
            self.inner.set(next, Source::Outside);
        }
    }
}

/// The eyedropper, shown once the desktop's screenshot portal answers.
#[cfg(target_os = "linux")]
fn eyedropper(inner: &Rc<Inner>) -> gtk::Button {
    use gtk::{gio, glib};
    let button = gtk::Button::builder()
        .icon_name("color-select-symbolic")
        .tooltip_text(gettext("Pick a color from the screen"))
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    super::name(&button, &gettext("Pick a color from the screen"));
    let proxy = Rc::new(RefCell::new(None::<gio::DBusProxy>));
    {
        let (button, proxy) = (button.clone(), Rc::clone(&proxy));
        glib::spawn_future_local(async move {
            let made = gio::DBusProxy::for_bus_future(
                gio::BusType::Session,
                gio::DBusProxyFlags::NONE,
                None,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Screenshot",
            )
            .await;
            // PickColor came with version 1; no version means no portal.
            if let Ok(p) = made
                && p.cached_property("version").is_some()
            {
                *proxy.borrow_mut() = Some(p);
                button.set_visible(true);
            }
        });
    }
    let weak = Rc::downgrade(inner);
    button.connect_clicked(move |_| {
        let (Some(inner), Some(proxy)) = (weak.upgrade(), proxy.borrow().clone()) else {
            return;
        };
        glib::spawn_future_local(async move {
            if let Some(rgb) = pick(&proxy).await {
                let hue = inner.hsva.get();
                inner.set(from_rgb(rgb, hue[3], hue[0]), Source::Drawn);
            }
        });
    });
    button
}

/// Asks the portal for one colour and waits for its answer: the reply to
/// the call names a request, whose Response signal carries the colour.
#[cfg(target_os = "linux")]
async fn pick(proxy: &gtk::gio::DBusProxy) -> Option<[f64; 3]> {
    use gtk::gio;
    use gtk::glib::VariantDict;
    use gtk::prelude::ToVariant;
    let connection = proxy.connection();
    let sender = connection
        .unique_name()?
        .trim_start_matches(':')
        .replace('.', "_");
    let token = format!("penguin_mail_{}", glib::random_int());
    let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
    let (reply, answer) = async_channel::bounded::<Option<[f64; 3]>>(1);
    let _subscription = connection.subscribe_to_signal(
        Some("org.freedesktop.portal.Desktop"),
        Some("org.freedesktop.portal.Request"),
        Some("Response"),
        Some(&path),
        None,
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let params = signal.parameters;
            let color = params
                .try_child_value(1)
                .and_then(|results| {
                    VariantDict::new(Some(&results))
                        .lookup::<(f64, f64, f64)>("color")
                        .ok()
                        .flatten()
                })
                .filter(|_| params.child_value(0).get::<u32>() == Some(0))
                .map(|(r, g, b)| [r, g, b]);
            let _ = reply.try_send(color);
        },
    );
    let options = VariantDict::new(None);
    options.insert_value("handle_token", &token.to_variant());
    let sent = proxy
        .call_future(
            "PickColor",
            Some(&("", options.end()).to_variant()),
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await;
    if sent.is_ok() {
        answer.recv().await.ok().flatten()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_survives_a_trip_through_hsv() {
        for hex in [
            "#ff0000", "#00ff00", "#0000ff", "#336699", "#c0ffee", "#000000", "#ffffff", "#808080",
        ] {
            let hsva = from_hex(hex, 0.0).expect("parses");
            assert_eq!(to_hex(hsva), hex);
        }
    }

    #[test]
    fn a_grey_keeps_the_hue_it_had() {
        let hsva = from_hex("#808080", 200.0).expect("parses");
        assert_eq!(hsva[0], 200.0);
    }

    #[test]
    fn alpha_is_written_only_below_full() {
        assert_eq!(
            to_hex(from_hex("#33669940", 0.0).expect("parses")),
            "#33669940"
        );
        assert_eq!(
            to_hex(from_hex("rgba(51, 102, 153, 1)", 0.0).expect("parses")),
            "#336699"
        );
    }

    #[test]
    fn bad_text_is_not_a_colour() {
        assert!(from_hex("#12", 0.0).is_none());
        assert!(from_hex("rgb(1,2)", 0.0).is_none());
    }
}
