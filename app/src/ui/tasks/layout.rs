//! Where the widgets named in the plan's layout table sit, read from the
//! live page. `MAILRS_DEMO_TASKS=measure` writes the report to the file
//! `MAILRS_DEMO_REPORT` names; a driver compares it with the table.

use std::fmt::Write as _;
use std::rc::Rc;

use adw::prelude::*;

use super::Tasks;

/// Every widget under `root`, in tree order.
fn below(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut child = root.first_child();
    while let Some(widget) = child {
        found.push(widget.clone());
        found.extend(below(&widget));
        child = widget.next_sibling();
    }
    found
}

fn first(root: &gtk::Widget, class: &str) -> Option<gtk::Widget> {
    below(root).into_iter().find(|w| w.has_css_class(class))
}

/// The first label under `widget`, or the widget itself.
fn first_label(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if widget.is::<gtk::Label>() {
        return Some(widget.clone());
    }
    below(widget).into_iter().find(|w| w.is::<gtk::Label>())
}

/// Where the first glyph of a label, entry or text view starts, in
/// `region`'s coordinates.
fn glyph(widget: &gtk::Widget, region: &gtk::Widget) -> Option<f32> {
    let at = widget.compute_bounds(region)?.x();
    let inside = if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        label.layout_offsets().0 as f32
    } else if widget.is::<gtk::Entry>() {
        // The text starts where the entry's inner text widget does.
        let text = below(widget).into_iter().find(|w| w.is::<gtk::Text>())?;
        return Some(text.compute_bounds(region)?.x());
    } else if let Some(view) = widget.downcast_ref::<gtk::TextView>() {
        let rect = view.iter_location(&view.buffer().start_iter());
        view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y())
            .0 as f32
    } else {
        0.0
    };
    Some(at + inside)
}

fn centre(widget: &gtk::Widget, region: &gtk::Widget) -> Option<f32> {
    let b = widget.compute_bounds(region)?;
    Some(b.x() + b.width() / 2.0)
}

/// How far `widget`'s far edge sits from `region`'s.
fn to_end(widget: &gtk::Widget, region: &gtk::Widget) -> Option<f32> {
    let b = widget.compute_bounds(region)?;
    Some(region.width() as f32 - (b.x() + b.width()))
}

impl Tasks {
    /// One line for each entry of the layout table: its name, what was
    /// measured, and what the table says. A widget not on screen is "none".
    pub fn layout_report(self: &Rc<Self>) -> String {
        let list: gtk::Widget = self.main.clone().upcast();
        let pane: gtk::Widget = self.pane.root.clone().upcast();
        let mut out = String::new();
        let mut line = |name: &str, measured: Option<f32>, wanted: f32| {
            let _ = match measured {
                Some(m) => writeln!(out, "{name}\t{m:.1}\t{wanted}"),
                None => writeln!(out, "{name}\tnone\t{wanted}"),
            };
        };
        let in_list = |class: &str| first(&list, class);
        line(
            "list title start",
            glyph(self.head_title.upcast_ref(), &list),
            26.0,
        );
        line(
            "list group heading start",
            in_list("tk-group")
                .and_then(|w| first_label(&w))
                .and_then(|w| glyph(&w, &list)),
            26.0,
        );
        let ring = in_list("tk-ring");
        line(
            "list circle start",
            ring.as_ref()
                .and_then(|w| w.compute_bounds(&list))
                .map(|b| b.x()),
            26.0,
        );
        line(
            "list circle centre",
            ring.as_ref().and_then(|w| centre(w, &list)),
            36.0,
        );
        line(
            "list entry plus centre",
            self.entry_frame
                .first_child()
                .and_then(|line| line.first_child())
                .and_then(|plus| centre(&plus, &list)),
            36.0,
        );
        line(
            "list entry text start",
            glyph(self.entry.upcast_ref(), &list),
            60.0,
        );
        line(
            "list task title start",
            in_list("tk-name").and_then(|w| glyph(&w, &list)),
            60.0,
        );
        line(
            "list detail line start",
            in_list("tk-meta")
                .and_then(|w| w.compute_bounds(&list))
                .map(|b| b.x()),
            60.0,
        );
        line(
            "list separator start",
            in_list("tk-sep")
                .and_then(|w| w.compute_bounds(&list))
                .map(|b| b.x()),
            60.0,
        );
        line(
            "list date end",
            in_list("tk-when").and_then(|w| to_end(&w, &list)),
            26.0,
        );

        let in_pane = |class: &str| first(&pane, class);
        let card = in_pane("tk-card");
        line(
            "pane card start",
            card.as_ref()
                .and_then(|w| w.compute_bounds(&pane))
                .map(|b| b.x()),
            22.0,
        );
        line(
            "pane card end",
            card.as_ref().and_then(|w| to_end(w, &pane)),
            22.0,
        );
        line(
            "pane heading start",
            in_pane("tk-lbl").and_then(|w| glyph(&w, &pane)),
            22.0,
        );
        let notes = in_pane("tk-notes");
        line(
            "pane notes start",
            notes
                .as_ref()
                .and_then(|w| w.compute_bounds(&pane))
                .map(|b| b.x()),
            22.0,
        );
        line(
            "pane notes end",
            notes.as_ref().and_then(|w| to_end(w, &pane)),
            22.0,
        );
        line(
            "pane circle centre",
            in_pane("tk-ring").and_then(|w| centre(&w, &pane)),
            44.0,
        );
        line(
            "pane icon centre",
            in_pane("tk-ric").and_then(|w| centre(&w, &pane)),
            44.0,
        );
        line(
            "pane avatar centre",
            in_pane("tk-m")
                .and_then(|w| w.first_child())
                .and_then(|w| centre(&w, &pane)),
            44.0,
        );
        line(
            "pane task name start",
            in_pane("tk-ptext").and_then(|w| glyph(&w, &pane)),
            65.0,
        );
        line(
            "pane row label start",
            in_pane("tk-rl").and_then(|w| glyph(&w, &pane)),
            65.0,
        );
        line(
            "pane sender start",
            in_pane("tk-from").and_then(|w| glyph(&w, &pane)),
            65.0,
        );
        line(
            "pane step text start",
            in_pane("tk-step")
                .and_then(|w| {
                    below(&w)
                        .into_iter()
                        .find(|c| c.is::<gtk::Label>() || c.is::<gtk::Entry>())
                })
                .and_then(|w| glyph(&w, &pane)),
            65.0,
        );
        out
    }
}
