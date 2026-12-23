//! Seasonal touches for Swift: which holiday dresses the window, in
//! `client::seasonal`'s words and colors, and its art as one sheet of
//! pictures and a list of steps for each frame.

use std::sync::Arc;

use mailrs_client::seasonal::art::{self, Look, Sketch, Step};
use mailrs_client::seasonal::look::{self, Page};
use mailrs_client::seasonal::play::{self, corner};
use mailrs_client::seasonal::{Holiday, Seasonal, SeasonalChange};
use mailrs_client::settings::Change;

use crate::settings::SettingsHandle;
use crate::{FfiError, PenguinMail};

/// The six holidays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum HolidayKind {
    Christmas,
    NewYear,
    LunarNewYear,
    Valentines,
    Easter,
    Halloween,
}

impl From<Holiday> for HolidayKind {
    fn from(holiday: Holiday) -> HolidayKind {
        match holiday {
            Holiday::Christmas => HolidayKind::Christmas,
            Holiday::NewYear => HolidayKind::NewYear,
            Holiday::LunarNewYear => HolidayKind::LunarNewYear,
            Holiday::Valentines => HolidayKind::Valentines,
            Holiday::Easter => HolidayKind::Easter,
            Holiday::Halloween => HolidayKind::Halloween,
        }
    }
}

impl From<HolidayKind> for Holiday {
    fn from(kind: HolidayKind) -> Holiday {
        match kind {
            HolidayKind::Christmas => Holiday::Christmas,
            HolidayKind::NewYear => Holiday::NewYear,
            HolidayKind::LunarNewYear => Holiday::LunarNewYear,
            HolidayKind::Valentines => Holiday::Valentines,
            HolidayKind::Easter => Holiday::Easter,
            HolidayKind::Halloween => Holiday::Halloween,
        }
    }
}

/// The season's accent, as `#rrggbb`. `fill` holds white text; `text` and
/// `dark_text` are the accent as a text color on a light and a dark window.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SeasonAccentData {
    pub accent: String,
    pub fill: String,
    pub text: String,
    pub dark_text: String,
}

/// The words under a scene.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SeasonWordsData {
    pub heading: String,
    pub line: String,
}

/// The dress of the window today.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SeasonData {
    pub holiday: HolidayKind,
    /// Whether decorations move: the switch is on and the system does not
    /// ask for less motion.
    pub moves: bool,
    /// None when the person keeps their own accent.
    pub accent: Option<SeasonAccentData>,
    /// The empty reading pane.
    pub reading: SeasonWordsData,
    /// The empty inbox.
    pub zero: SeasonWordsData,
}

/// The greeting on a holiday's first day, and its button, which switches
/// Seasonal Touches off.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SeasonGreetingData {
    pub holiday: HolidayKind,
    pub line: String,
    pub button: String,
}

fn words(page: Page, holiday: Holiday) -> SeasonWordsData {
    let words = page.words(holiday);
    SeasonWordsData {
        heading: words.heading,
        line: words.line,
    }
}

fn season(seasonal: &Seasonal, less_motion: bool) -> Option<SeasonData> {
    let holiday = seasonal.today(look::today())?;
    Some(SeasonData {
        holiday: holiday.into(),
        moves: play::moves(seasonal.motion, less_motion),
        accent: seasonal.colour.then(|| {
            let accent = holiday.accent();
            SeasonAccentData {
                accent: accent.accent.into(),
                fill: accent.fill.into(),
                text: accent.text.into(),
                dark_text: accent.dark_text.into(),
            }
        }),
        reading: words(Page::Reading, holiday),
        zero: words(Page::Zero, holiday),
    })
}

#[uniffi::export]
impl PenguinMail {
    /// The holiday dressing the window today, or none. Ask again when
    /// `EffectKind::Seasonal` comes, when the day changes, and when the
    /// system starts or stops asking for less motion.
    pub async fn season(&self, less_motion: bool) -> Result<Option<SeasonData>, FfiError> {
        self.run(move |owned| {
            Box::pin(async move { season(&owned.settings.settings().seasonal, less_motion) })
        })
        .await
    }

    /// The greeting still owed today, once per holiday and year. Asking
    /// counts as showing it.
    pub async fn greet_season(&self) -> Result<Option<SeasonGreetingData>, FfiError> {
        self.run(|owned| {
            Box::pin(async move {
                let seasonal = owned.settings.settings().seasonal;
                let today = look::today();
                let holiday = seasonal.today(today)?;
                if !seasonal.greeting_due(holiday, today) {
                    return None;
                }
                if let Some(change) = Seasonal::greeted(holiday, today) {
                    owned.change_settings(Change::Seasonal(change));
                }
                Some(SeasonGreetingData {
                    holiday: holiday.into(),
                    line: holiday.toast(),
                    button: look::turn_off(),
                })
            })
        })
        .await
    }

    /// The greeting's Turn Off.
    pub async fn turn_season_off(&self) -> Result<(), FfiError> {
        self.run(|owned| {
            Box::pin(async move {
                owned.change_settings(Change::Seasonal(SeasonalChange::Touches(false)));
            })
        })
        .await
    }
}

/// A holiday's tile in Settings > Appearance.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HolidayTileData {
    pub holiday: HolidayKind,
    /// The key of its switch, for `set_switch`.
    pub key: String,
    pub name: String,
    /// "1 to 26 Dec", with the year for a holiday whose dates move.
    pub dates: String,
    pub on: bool,
}

/// The holidays under the Seasonal Touches switches.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HolidaysData {
    pub title: String,
    pub description: String,
    pub tiles: Vec<HolidayTileData>,
    /// Off while Seasonal Touches is.
    pub enabled: bool,
}

#[uniffi::export]
impl SettingsHandle {
    /// The Holidays group of the Appearance pane.
    pub async fn holidays(&self) -> Result<HolidaysData, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { tiles(&owned.settings.settings().seasonal) })
        })
        .await
    }
}

fn tiles(seasonal: &Seasonal) -> HolidaysData {
    let holidays = look::holidays(seasonal, look::today());
    HolidaysData {
        title: holidays.title,
        description: holidays.description,
        tiles: holidays
            .tiles
            .into_iter()
            .map(|tile| HolidayTileData {
                holiday: tile.holiday.into(),
                key: tile.key,
                name: tile.name,
                dates: tile.dates,
                on: tile.on,
            })
            .collect(),
        enabled: holidays.enabled,
    }
}

/// A rectangle in the art's own units, or a cell of the sheet in pixels.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct SeasonRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A matrix as SVG and Core Graphics write one.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct SeasonMatrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl From<art::Matrix> for SeasonMatrix {
    fn from([a, b, c, d, tx, ty]: art::Matrix) -> SeasonMatrix {
        SeasonMatrix { a, b, c, d, tx, ty }
    }
}

/// An ellipse, in the box around it, that cuts what is drawn.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct SeasonClip {
    pub around: SeasonRect,
    pub matrix: SeasonMatrix,
}

/// One step of a frame. Each matrix places its picture in the whole scene.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Enum)]
pub enum SeasonStep {
    /// The sheet's cell `picture` goes at `at`.
    Picture {
        picture: u32,
        at: SeasonRect,
        matrix: SeasonMatrix,
    },
    /// Everything up to the matching `Close` is cut to `clip` and drawn
    /// together at `opacity`.
    Open {
        clip: Option<SeasonClip>,
        opacity: f64,
    },
    Close,
}

/// A frame of a scene.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SeasonFrame {
    pub steps: Vec<SeasonStep>,
    /// The whole scene's opacity, while it fades in.
    pub opacity: f64,
    /// Whether another frame is owed. Once it is not, this one stays.
    pub playing: bool,
}

/// Every picture of a scene in one SVG, to draw once and cut up.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SeasonSheet {
    pub svg: String,
    pub width: u32,
    pub height: u32,
    /// Where each picture is in the sheet, in pixels.
    pub cells: Vec<SeasonRect>,
}

/// A holiday's scene, laid out for one size and style.
#[derive(uniffi::Object)]
pub struct SeasonScene {
    sketch: Sketch,
    sheet: SeasonSheet,
}

/// Lays out `holiday`'s scene at `scale` device pixels to a unit of art,
/// for a dark window or a light one. `still` art never moves and leaves
/// out what only falls, as the tiles in Settings do. It reads the art, so
/// it is no work for the main thread.
#[uniffi::export]
pub fn season_scene(
    holiday: HolidayKind,
    dark: bool,
    scale: f64,
    still: bool,
) -> Option<Arc<SeasonScene>> {
    let look = Look {
        dark,
        scale: scale.clamp(0.1, 8.0) as f32,
        still,
    };
    let sketch = art::scene(holiday.into())?.sketch(&look, !still);
    let sheet = art::sheet(&sketch, &look);
    let sheet = SeasonSheet {
        svg: sheet.svg,
        width: sheet.width,
        height: sheet.height,
        cells: sheet
            .cells
            .into_iter()
            .map(|(x, y, width, height)| SeasonRect {
                x: x.into(),
                y: y.into(),
                width: width.into(),
                height: height.into(),
            })
            .collect(),
    };
    Some(Arc::new(SeasonScene { sketch, sheet }))
}

#[uniffi::export]
impl SeasonScene {
    /// The scene's width in its own units.
    pub fn width(&self) -> f64 {
        self.sketch.w.into()
    }

    pub fn height(&self) -> f64 {
        self.sketch.h.into()
    }

    pub fn sheet(&self) -> SeasonSheet {
        self.sheet.clone()
    }

    /// The scene `seconds` after it came into view, or at rest for none,
    /// with the confetti `burst` seconds into its flight over it.
    pub fn frame(&self, seconds: Option<f64>, burst: Option<f64>) -> SeasonFrame {
        let burst = burst.filter(|&since| play::bursting(since));
        let settled = seconds.is_none_or(|s| play::settled(s, burst.is_some()));
        let at = seconds.map(|s| if settled { play::SETTLE_SECONDS } else { s });
        SeasonFrame {
            steps: self.sketch.steps(at, burst).into_iter().map(step).collect(),
            opacity: at.map_or(1.0, play::fade),
            playing: !settled,
        }
    }
}

fn step(step: Step) -> SeasonStep {
    match step {
        Step::Picture {
            picture,
            at,
            matrix,
        } => SeasonStep::Picture {
            picture: picture as u32,
            at: SeasonRect {
                x: at.x.into(),
                y: at.y.into(),
                width: at.w.into(),
                height: at.h.into(),
            },
            matrix: matrix.into(),
        },
        Step::Open { clip, opacity } => SeasonStep::Open {
            clip: clip.map(|([cx, cy, rx, ry], matrix)| SeasonClip {
                around: SeasonRect {
                    x: (cx - rx).into(),
                    y: (cy - ry).into(),
                    width: (rx * 2.0).into(),
                    height: (ry * 2.0).into(),
                },
                matrix: matrix.into(),
            }),
            opacity,
        },
        Step::Close => SeasonStep::Close,
    }
}

/// The hatted mark, as SVG.
#[uniffi::export]
pub fn season_icon(holiday: HolidayKind) -> String {
    art::icon(holiday.into()).into()
}

/// The penguin on the edge of the Next event card, in points.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct SeasonCornerData {
    pub width: f64,
    pub height: f64,
    /// How far its picture goes below the card's edge, so its feet rest
    /// on it.
    pub lower: f64,
    /// The shortest sidebar with room for it.
    pub tall_enough: f64,
    /// How long its hop takes, in seconds.
    pub hop_seconds: f64,
}

#[uniffi::export]
pub fn season_corner() -> SeasonCornerData {
    let (wide, tall) = art::ICON;
    let width = f64::from(corner::WIDTH);
    SeasonCornerData {
        width,
        height: width * f64::from(tall) / f64::from(wide),
        lower: corner::LOWER.into(),
        tall_enough: corner::TALL_ENOUGH.into(),
        hop_seconds: corner::TOTAL_MS / 1000.0,
    }
}

/// How far below its place the penguin stands, `progress` of the way
/// through its hop.
#[uniffi::export]
pub fn season_corner_sunk(progress: f64) -> f64 {
    corner::sunk(progress)
}
