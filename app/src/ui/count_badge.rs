//! A count drawn beside a control that already announces the full number.

use std::cell::RefCell;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, pango};

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::CountBadge)]
    pub struct CountBadge {
        #[property(get, set = Self::set_label, explicit_notify)]
        label: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CountBadge {
        const NAME: &'static str = "MailrsCountBadge";
        type Type = super::CountBadge;
        type ParentType = gtk::Widget;

        fn class_init(class: &mut Self::Class) {
            class.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for CountBadge {}

    impl WidgetImpl for CountBadge {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (ink, line) = self.layout(&self.label.borrow()).pixel_extents();
            let size = if orientation == gtk::Orientation::Horizontal {
                ink.width().max(line.width())
            } else {
                ink.height().max(line.height())
            };
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let badge = self.obj();
            let layout = self.layout(&self.label.borrow());
            let (ink, _) = layout.extents();
            let (digit, _) = self.layout("0").extents();
            snapshot.save();
            snapshot.translate(&ink_origin(
                badge.width(),
                badge.height(),
                ink,
                digit.y(),
                layout.baseline(),
                badge.scale_factor(),
            ));
            snapshot.append_layout(&layout, &badge.color());
            snapshot.restore();
        }
    }

    impl CountBadge {
        fn set_label(&self, label: String) {
            if *self.label.borrow() == label {
                return;
            }
            self.label.replace(label);
            let badge = self.obj();
            badge.queue_resize();
            badge.notify_label();
        }

        fn layout(&self, text: &str) -> pango::Layout {
            let layout = self.obj().create_pango_layout(Some(text));
            let attributes = pango::AttrList::new();
            attributes.insert(pango::AttrFontFeatures::new("tnum"));
            layout.set_attributes(Some(&attributes));
            layout
        }
    }
}

glib::wrapper! {
    pub struct CountBadge(ObjectSubclass<imp::CountBadge>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

// The line box reserves space for marks and descenders the badge does not use,
// so the digits are centred by their own height: from `digit_top`, the top of a
// "0", down to the baseline. The baseline lands on a whole device pixel, which
// keeps the digits sharp. GTK rounds a baseline between two pixels by itself,
// and that drew the count a pixel high. Every count shares the "0", so badges
// side by side sit on one line.
fn ink_origin(
    width: i32,
    height: i32,
    ink: pango::Rectangle,
    digit_top: i32,
    baseline: i32,
    scale: i32,
) -> graphene::Point {
    let pixels = |units: i32| units as f32 / pango::SCALE as f32;
    let snap = |at: f32| (at * scale as f32).round() / scale as f32;
    let digits = pixels(baseline - digit_top);
    graphene::Point::new(
        snap((width as f32 - pixels(ink.width())) / 2.0 - pixels(ink.x())),
        snap((height as f32 + digits) / 2.0) - pixels(baseline),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_ink_with_fractional_bearings() {
        let scale = pango::SCALE;
        let ink = pango::Rectangle::new(-scale / 4, 3 * scale / 2, 27 * scale / 2, 9 * scale);
        let at = |device| ink_origin(22, 18, ink, 3 * scale / 2, 21 * scale / 2, device);
        assert_eq!(at(2), graphene::Point::new(4.5, 3.0));
        assert_eq!(at(1).x(), 5.0);
    }

    /// Ubuntu Sans at 11 px in the 18 px badge: "1" and "21" have tops at
    /// different heights, and the baseline falls between two pixels.
    #[test]
    fn every_count_stands_on_the_same_whole_pixel_with_even_room() {
        let units = |px: f32| (px * pango::SCALE as f32).round() as i32;
        let (top, baseline) = (units(2.54), units(10.34));
        for (y, height) in [(2.72, 7.62), (2.54, 7.96), (2.67, 7.82), (2.54, 7.80)] {
            let ink = pango::Rectangle::new(0, units(y), units(6.0), units(height));
            let line = ink_origin(18, 18, ink, top, baseline, 1).y() + 10.34;
            assert!((line - 13.0).abs() < 0.01, "stands at {line}");
        }
    }
}
