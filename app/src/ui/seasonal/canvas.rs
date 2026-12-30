//! The widget that draws seasonal art: a scene, or a garland. It loads
//! the art when it is on screen, moves its groups from a tick callback
//! and gives the textures back once it has been off screen a while.
//!
//! Motion runs only while the widget is mapped, GTK's enable-animations
//! setting is on, the person's Moving Decorations switch is on and the
//! art is not a still preview. Otherwise it draws the mockup's still
//! frame, every group at rest.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib, graphene, gsk};
use mailrs_client::seasonal::Holiday;
use mailrs_client::seasonal::anim::Pose;
use mailrs_client::seasonal::art::{
    self, Group, Look, Node, Painter, Rect, Sheet, Sketch, sheet, walk,
};
use mailrs_client::seasonal::play::{SETTLE_SECONDS, bursting, fade, moves, settled};

/// How long art stays drawn after its widget leaves the screen.
const KEEP: u32 = 30;

/// What a canvas draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Part {
    /// A scene, wanting `width` units of room at most.
    Scene { width: f32 },
}

/// What the loaded art was drawn for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Want {
    holiday: Holiday,
    dark: bool,
    /// Device pixels to a unit of art, in eighths.
    eighths: u32,
    still: bool,
}

thread_local! {
    /// One sheet is drawn at a time: glycin starts a sandbox for each, and
    /// six preview tiles asking together would start six.
    static TURN: Rc<futures::lock::Mutex<()>> = Rc::new(futures::lock::Mutex::new(()));
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Canvas {
    /// A canvas for `part`. `still` art never moves and leaves out what
    /// only falls: the preview tiles.
    pub fn new(part: Part, still: bool) -> Canvas {
        let canvas: Canvas = glib::Object::new();
        canvas.imp().part.set(part);
        canvas.imp().still.set(still);
        canvas
    }

    pub fn set_holiday(&self, holiday: Option<Holiday>) {
        if self.imp().holiday.replace(holiday) != holiday {
            self.imp().ensure();
            self.queue_draw();
        }
    }

    /// Whether the person's Moving Decorations switch is on.
    pub fn set_motion(&self, on: bool) {
        if self.imp().motion.replace(on) != on {
            self.imp().wake();
            self.queue_draw();
        }
    }

    /// One burst of confetti over the scene.
    pub fn burst(&self) {
        // The scene may not be drawn yet: the inbox empties as its page
        // appears, so the burst waits for the first frame that moves.
        let imp = self.imp();
        if !imp.still.get() && moves(imp.motion.get(), !animations_on()) {
            imp.burst_due.set(true);
            imp.retick();
            self.queue_draw();
        }
    }

    /// Whether anything is loaded: for tests and screenshots.
    pub fn is_drawn(&self) -> bool {
        self.imp().art.borrow().is_some()
    }
}

fn animations_on() -> bool {
    gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations())
}

/// Drawn art: the tree, and a texture for each picture in it.
pub struct Art {
    w: f32,
    h: f32,
    tree: Vec<Node>,
    confetti: Vec<Node>,
    textures: Vec<gdk::Texture>,
}

/// The art, read and drawn to textures on the thread that calls.
fn make(want: Want) -> Option<Art> {
    let look = Look {
        dark: want.dark,
        scale: want.eighths as f32 / 8.0,
        still: want.still,
    };
    let sketch = art::scene(want.holiday)?.sketch(&look, !want.still);
    let textures = render(&sketch, &look)?;
    Some(Art {
        w: sketch.w,
        h: sketch.h,
        tree: sketch.tree,
        confetti: sketch.confetti,
        textures,
    })
}

/// A texture of a pixbuf's pixels, without the deprecated conversion.
pub fn texture_of(pixbuf: &gtk::gdk_pixbuf::Pixbuf) -> gdk::Texture {
    let format = if pixbuf.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    gdk::MemoryTexture::new(
        pixbuf.width(),
        pixbuf.height(),
        format,
        &pixbuf.read_pixel_bytes(),
        pixbuf.rowstride() as usize,
    )
    .upcast()
}

/// Draws the sheet and cuts it into one texture per cell. Run on a thread
/// of its own: glycin may take a while to answer.
pub fn render(sketch: &Sketch, look: &Look) -> Option<Vec<gdk::Texture>> {
    if sketch.pieces.is_empty() {
        return Some(Vec::new());
    }
    let Sheet {
        svg,
        width,
        height,
        cells,
    } = sheet(sketch, look);
    let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(svg.into_bytes()));
    let pixbuf = gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        width as i32,
        height as i32,
        false,
        gio::Cancellable::NONE,
    )
    .map_err(|err| tracing::warn!(error = %err, "could not draw the seasonal art"))
    .ok()?;
    let pixels = pixbuf.read_pixel_bytes();
    let stride = pixbuf.rowstride() as usize;
    let channels = pixbuf.n_channels() as usize;
    if channels != 4 || pixbuf.width() as u32 != width {
        tracing::warn!(
            channels,
            "the seasonal art came back without an alpha channel"
        );
        return None;
    }
    Some(
        cells
            .into_iter()
            .map(|(x, y, w, h)| {
                let mut rows = Vec::with_capacity((w * h * 4) as usize);
                for row in y..y + h {
                    let from = row as usize * stride + x as usize * 4;
                    rows.extend_from_slice(&pixels[from..from + w as usize * 4]);
                }
                gdk::MemoryTexture::new(
                    w as i32,
                    h as i32,
                    gdk::MemoryFormat::R8g8b8a8,
                    &glib::Bytes::from_owned(rows),
                    w as usize * 4,
                )
                .upcast()
            })
            .collect(),
    )
}

mod imp {
    use super::*;

    pub struct Canvas {
        pub part: Cell<Part>,
        pub still: Cell<bool>,
        pub holiday: Cell<Option<Holiday>>,
        pub motion: Cell<bool>,
        pub art: RefCell<Option<(Want, Art)>>,
        /// What a load in flight is for.
        pub loading: Cell<Option<Want>>,
        pub tick: RefCell<Option<gtk::TickCallbackId>>,
        /// The frame time the art's motion counts from, and the latest.
        pub began: Cell<Option<i64>>,
        pub now: Cell<i64>,
        /// The art has played its time and stands still at its last frame.
        pub settled: Cell<bool>,
        pub burst_due: Cell<bool>,
        pub burst_began: Cell<Option<i64>>,
        pub keep: RefCell<Option<glib::SourceId>>,
        pub resize: RefCell<Option<glib::SourceId>>,
        pub watching: RefCell<Vec<(glib::Object, glib::SignalHandlerId)>>,
    }

    impl Default for Canvas {
        fn default() -> Self {
            Canvas {
                part: Cell::new(Part::Scene { width: 300.0 }),
                still: Cell::new(false),
                holiday: Cell::new(None),
                motion: Cell::new(true),
                art: RefCell::default(),
                loading: Cell::new(None),
                tick: RefCell::default(),
                began: Cell::new(None),
                now: Cell::new(0),
                settled: Cell::new(false),
                burst_due: Cell::new(false),
                burst_began: Cell::new(None),
                keep: RefCell::default(),
                resize: RefCell::default(),
                watching: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "MailrsSeasonalCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            // Decoration: a screen reader reads the greeting beside it.
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_can_target(false);
        }

        fn dispose(&self) {
            self.unwatch();
            self.stop();
        }
    }

    impl WidgetImpl for Canvas {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (nominal_w, nominal_h) = match self.part.get() {
                Part::Scene { width } => (width, width * 300.0 / 520.0),
            };
            match orientation {
                gtk::Orientation::Horizontal => (0, nominal_w as i32, -1, -1),
                _ => {
                    let h = if for_size > 0 {
                        (for_size as f32 * nominal_h / nominal_w).ceil() as i32
                    } else {
                        nominal_h as i32
                    };
                    // It draws to fit whatever it is given, so it asks for no
                    // minimum and only hopes for its natural height.
                    (0, h, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            self.ensure();
        }

        fn map(&self) {
            self.parent_map();
            if let Some(keep) = self.keep.take() {
                keep.remove();
            }
            self.watch();
            self.ensure();
            self.wake();
        }

        fn unmap(&self) {
            self.burst_due.set(false);
            self.unwatch();
            self.stop();
            if let Some(resize) = self.resize.take() {
                resize.remove();
            }
            let weak = self.obj().downgrade();
            if let Some(old) = self.keep.replace(Some(glib::timeout_add_seconds_local_once(
                KEEP,
                move || {
                    if let Some(canvas) = weak.upgrade() {
                        canvas.imp().keep.take();
                        if !canvas.is_mapped() {
                            canvas.imp().art.take();
                            canvas.imp().loading.take();
                        }
                    }
                },
            ))) {
                old.remove();
            }
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let art = self.art.borrow();
            let Some((_, art)) = art.as_ref() else {
                return;
            };
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            let fit = match self.part.get() {
                Part::Scene { .. } => (width / art.w).min(height / art.h),
            };
            let (left, top) = match self.part.get() {
                Part::Scene { .. } => ((width - art.w * fit) / 2.0, (height - art.h * fit) / 2.0),
            };
            let seconds = self.seconds();
            let shown = match (self.moving(), seconds) {
                (true, Some(s)) => fade(s) as f32,
                _ => 1.0,
            };
            snapshot.save();
            snapshot.translate(&graphene::Point::new(left, top));
            snapshot.scale(fit, fit);
            if shown < 1.0 {
                snapshot.push_opacity(f64::from(shown));
            }
            let mut brush = Brush {
                snapshot,
                textures: &art.textures,
            };
            walk(&art.tree, seconds, &mut brush);
            if let Some(began) = self.burst_began.get() {
                let since = (self.now.get() - began) as f64 / 1e6;
                if self.moving() && bursting(since) {
                    walk(&art.confetti, Some(since), &mut brush);
                }
            }
            if shown < 1.0 {
                snapshot.pop();
            }
            snapshot.restore();
        }
    }

    impl Canvas {
        /// Whether the art moves now.
        pub fn moving(&self) -> bool {
            !self.still.get()
                && moves(self.motion.get(), !animations_on())
                && self.obj().is_mapped()
                && self.art.borrow().is_some()
        }

        /// Seconds into the art's motion, or none for the still frame.
        fn seconds(&self) -> Option<f64> {
            if !self.moving() {
                return None;
            }
            if self.settled.get() {
                return Some(SETTLE_SECONDS);
            }
            self.began
                .get()
                .map(|began| (self.now.get() - began) as f64 / 1e6)
        }

        fn want(&self) -> Option<Want> {
            let holiday = self.holiday.get()?;
            let obj = self.obj();
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            if width < 1.0 || height < 1.0 {
                return None;
            }
            let factor = obj.scale_factor() as f32;
            let units = match self.part.get() {
                Part::Scene { .. } => width.min(height * 520.0 / 300.0) / 520.0,
            };
            Some(Want {
                holiday,
                dark: adw::StyleManager::default().is_dark(),
                eighths: (units * factor * 8.0).ceil().max(1.0) as u32,
                still: self.still.get(),
            })
        }

        /// Loads the art if what is loaded is not what is wanted.
        pub fn ensure(&self) {
            let obj = self.obj();
            if !obj.is_mapped() {
                return;
            }
            let Some(want) = self.want() else {
                self.art.take();
                return;
            };
            if self.loading.get() == Some(want) {
                return;
            }
            if let Some((have, _)) = self.art.borrow().as_ref() {
                let same =
                    (have.holiday, have.dark, have.still) == (want.holiday, want.dark, want.still);
                // Art drawn a little too small or a lot too big keeps
                // serving until a resize settles.
                let close = want.eighths <= have.eighths + have.eighths / 32
                    && want.eighths * 2 >= have.eighths;
                if same && close {
                    return;
                }
                if same && self.resize.borrow().is_none() {
                    let weak = obj.downgrade();
                    let id = glib::timeout_add_local_once(Duration::from_millis(250), move || {
                        if let Some(canvas) = weak.upgrade() {
                            canvas.imp().resize.take();
                            canvas.imp().start(canvas.imp().want());
                        }
                    });
                    self.resize.replace(Some(id));
                    return;
                }
                if same {
                    return;
                }
            }
            self.start(Some(want));
        }

        fn start(&self, want: Option<Want>) {
            let Some(want) = want else { return };
            if self.loading.get() == Some(want) {
                return;
            }
            self.loading.set(Some(want));
            let weak = self.obj().downgrade();
            glib::spawn_future_local(async move {
                let turn = TURN.with(Rc::clone);
                let _turn = turn.lock().await;
                let Some(canvas) = weak.upgrade() else { return };
                if canvas.imp().loading.get() != Some(want) {
                    return;
                }
                let art = crate::ui::texture::off_thread(crate::ui::texture::WAIT, move || {
                    make(want)
                })
                .await
                .flatten();
                let Some(canvas) = weak.upgrade() else { return };
                let imp = canvas.imp();
                if imp.loading.get() != Some(want) {
                    return;
                }
                imp.loading.take();
                if let Some(art) = art {
                    // A new size or a new style keeps the motion going; a
                    // new holiday starts it afresh, with the penguin's entrance.
                    let same_holiday = imp
                        .art
                        .borrow()
                        .as_ref()
                        .is_some_and(|(have, _)| have.holiday == want.holiday);
                    imp.art.replace(Some((want, art)));
                    if !same_holiday {
                        imp.began.set(None);
                    }
                    if !same_holiday {
                        imp.settled.set(false);
                    }
                    imp.retick();
                    canvas.queue_draw();
                }
            });
        }

        /// Plays the art again from the start: it came into view.
        pub fn wake(&self) {
            self.settled.set(false);
            self.began.set(None);
            self.retick();
            self.obj().queue_draw();
        }

        /// Whether frames are still owed: the art is playing, or a burst is.
        fn owes_frames(&self) -> bool {
            self.moving()
                && (!self.settled.get() || self.burst_due.get() || self.burst_began.get().is_some())
        }

        /// Starts or stops the tick to match whether frames are owed.
        pub fn retick(&self) {
            let owed = self.owes_frames();
            let ticking = self.tick.borrow().is_some();
            if owed && !ticking {
                let id = self.obj().add_tick_callback(|canvas, clock| {
                    let imp = canvas.imp();
                    let now = clock.frame_time();
                    imp.now.set(now);
                    if imp.began.get().is_none() {
                        imp.began.set(Some(now));
                    }
                    if imp.burst_due.take() {
                        imp.burst_began.set(Some(now));
                    }
                    if let Some(began) = imp.burst_began.get()
                        && !bursting((now - began) as f64 / 1e6)
                    {
                        imp.burst_began.set(None);
                    }
                    let elapsed = imp
                        .began
                        .get()
                        .map_or(0.0, |began| (now - began) as f64 / 1e6);
                    let burst_on = imp.burst_began.get().is_some();
                    if !imp.settled.get() && settled(elapsed, burst_on) {
                        imp.settled.set(true);
                    }
                    canvas.queue_draw();
                    if imp.settled.get() && !burst_on {
                        // The last frame stays; the next map, focus or
                        // change of season plays it again.
                        imp.tick.take();
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                });
                self.tick.replace(Some(id));
            } else if !owed && ticking {
                self.stop();
                if !self.moving() {
                    self.began.set(None);
                    self.settled.set(false);
                }
                self.obj().queue_draw();
            }
        }

        fn stop(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
        }

        /// While on screen, follow what changes the drawing: the style,
        /// the display's scale and GTK's animation switch.
        fn watch(&self) {
            let mut watching = self.watching.borrow_mut();
            if !watching.is_empty() {
                return;
            }
            let obj = self.obj();
            let style = adw::StyleManager::default();
            let weak = obj.downgrade();
            let id = style.connect_dark_notify(move |_| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.imp().ensure();
                }
            });
            watching.push((style.upcast(), id));
            if let Some(settings) = gtk::Settings::default() {
                let weak = obj.downgrade();
                let id = settings.connect_gtk_enable_animations_notify(move |_| {
                    if let Some(canvas) = weak.upgrade() {
                        canvas.imp().retick();
                        canvas.queue_draw();
                    }
                });
                watching.push((settings.upcast(), id));
            }
            if let Some(window) = obj.root().and_downcast::<gtk::Window>() {
                let weak = obj.downgrade();
                let id = window.connect_is_active_notify(move |window| {
                    if let Some(canvas) = weak.upgrade()
                        && window.is_active()
                    {
                        canvas.imp().wake();
                    }
                });
                watching.push((window.upcast(), id));
            }
            let weak = obj.downgrade();
            let id = obj.connect_scale_factor_notify(move |_| {
                if let Some(canvas) = weak.upgrade() {
                    canvas.imp().ensure();
                }
            });
            watching.push((obj.clone().upcast(), id));
        }

        fn unwatch(&self) {
            for (object, id) in self.watching.take() {
                object.disconnect(id);
            }
        }
    }
}

fn rect(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x, r.y, r.w, r.h)
}

/// An SVG matrix as steps GTK knows to be flat. A computer without graphics
/// support draws with cairo, which paints anything under a plain matrix as a
/// pink block.
fn flat([a, b, c, d, e, f]: [f32; 6]) -> gsk::Transform {
    let across = a.hypot(b);
    let area = a * d - b * c;
    gsk::Transform::new()
        .translate(&graphene::Point::new(e, f))
        .rotate(b.atan2(a).to_degrees())
        .skew(((a * c + b * d) / area).atan().to_degrees(), 0.0)
        .scale(across, area / across)
}

/// Draws the art's walk into a snapshot.
struct Brush<'a> {
    snapshot: &'a gtk::Snapshot,
    textures: &'a [gdk::Texture],
}

impl Brush<'_> {
    fn faded(pose: Option<Pose>) -> Option<f64> {
        pose.map(|pose| pose.opacity).filter(|&o| o < 0.999)
    }
}

impl Painter for Brush<'_> {
    fn enter(&mut self, group: &Group, pose: Option<Pose>) {
        let snapshot = self.snapshot;
        snapshot.save();
        if let Some(matrix) = group.matrix {
            snapshot.transform(Some(&flat(matrix)));
        }
        if let Some([cx, cy, rx, ry]) = group.clip {
            let size = graphene::Size::new(rx, ry);
            let ellipse = gsk::RoundedRect::new(
                graphene::Rect::new(cx - rx, cy - ry, rx * 2.0, ry * 2.0),
                size,
                size,
                size,
                size,
            );
            snapshot.push_rounded_clip(&ellipse);
        }
        if let (Some(anim), Some(pose)) = (&group.anim, pose) {
            let (ox, oy) = anim.origin;
            snapshot.translate(&graphene::Point::new(ox, oy));
            snapshot.translate(&graphene::Point::new(pose.tx as f32, pose.ty as f32));
            snapshot.rotate(pose.rot as f32);
            snapshot.scale(pose.sx as f32, pose.sy as f32);
            snapshot.translate(&graphene::Point::new(-ox, -oy));
        }
        if let Some(opacity) = Brush::faded(pose) {
            snapshot.push_opacity(opacity);
        }
    }

    fn picture(&mut self, picture: usize, at: Rect) {
        if let Some(texture) = self.textures.get(picture) {
            self.snapshot.append_texture(texture, &rect(at));
        }
    }

    fn leave(&mut self, group: &Group, pose: Option<Pose>) {
        if Brush::faded(pose).is_some() {
            self.snapshot.pop();
        }
        if group.clip.is_some() {
            self.snapshot.pop();
        }
        self.snapshot.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_matrix_stays_flat_and_keeps_its_place() {
        for m in [
            [0.74, 0.0, 0.0, 0.74, 170.0, 70.0],
            [0.85, -0.53, 0.53, 0.85, 158.0, 140.0],
            [-1.0, 0.0, 0.0, 1.0, 40.0, 0.0],
            [2.0, 0.5, 0.75, 1.5, 3.0, 4.0],
        ] {
            let flat = flat(m);
            assert!(flat.category() >= gsk::TransformCategory::_2d, "{m:?}");
            let (a, b, c, d, e, f) = flat.to_2d();
            for (now, was) in [a, b, c, d, e, f].into_iter().zip(m) {
                assert!((now - was).abs() < 1e-4, "{m:?} became {flat:?}");
            }
        }
    }
}
