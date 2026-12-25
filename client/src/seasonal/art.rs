//! The seasonal art: a tree of moving groups and static pictures, made
//! by `scripts/seasonal-art.mjs` from the approved mockup, and the walk
//! that says where each picture stands at a moment.
//!
//! Each static run of shapes (a leaf) is a piece of SVG. All of a tree's
//! leaves go into one SVG [`Sheet`], which a front end draws once with
//! what its system has and cuts into one picture each. Then [`walk`]
//! hands the groups and the pictures to a front end's [`Painter`], frame
//! by frame; no web view takes part.

use serde::Deserialize;

use super::Holiday;
use super::anim::{Anim, Ease, Kind, Pose};
use super::play;

/// What `scripts/seasonal-art.mjs` wrote for one moving or static group.
#[derive(Debug, Deserialize)]
#[serde(tag = "t")]
enum Raw {
    #[serde(rename = "g")]
    Group {
        m: Option<[f32; 6]>,
        anim: Option<Box<RawAnim>>,
        clip: Option<[f32; 4]>,
        #[serde(default)]
        kids: Vec<Raw>,
    },
    #[serde(rename = "l")]
    Leaf {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        svg: String,
    },
}

#[derive(Debug, Deserialize)]
struct RawAnim {
    name: String,
    dur: f64,
    delay: f64,
    ease: String,
    iter: String,
    dir: String,
    fill: String,
    origin: [f32; 2],
    #[serde(default)]
    vars: std::collections::HashMap<String, f64>,
}

/// One scene's file: the tree, its confetti, and the sky's two colours.
#[derive(Debug, Deserialize)]
pub struct RawScene {
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    sky: Sky,
    tree: Vec<Raw>,
    #[serde(default)]
    confetti: Vec<Raw>,
}

#[derive(Debug, Default, Deserialize)]
struct Sky {
    light: Vec<String>,
    dark: Vec<String>,
}

/// A rectangle in the art's own units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Debug)]
pub enum Node {
    Group(Group),
    /// A picture, by its place in [`Sketch::pieces`], and where it goes.
    Leaf {
        at: Rect,
        picture: usize,
    },
}

#[derive(Debug)]
pub struct Group {
    pub matrix: Option<[f32; 6]>,
    pub anim: Option<Anim>,
    /// An ellipse the group's contents are cut to: centre and radii.
    pub clip: Option<[f32; 4]>,
    pub kids: Vec<Node>,
}

/// A picture still to draw: its place in the art and its SVG.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub at: Rect,
    pub svg: String,
}

/// The colours and style a sheet is drawn in.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub dark: bool,
    pub scale: f32,
    /// Leave out what only moves, for art that never does.
    pub still: bool,
}

fn anim_of(raw: &RawAnim) -> Option<Anim> {
    let kind = Kind::named(&raw.name)?;
    Some(Anim {
        kind,
        duration: raw.dur,
        delay: raw.delay,
        ease: Ease::parse(&raw.ease),
        alternate: raw.dir.contains("alternate"),
        infinite: raw.iter == "infinite",
        fill: raw.fill == "both" || raw.fill == "backwards",
        origin: (raw.origin[0], raw.origin[1]),
        end: (
            raw.vars.get("--dx").copied().unwrap_or(0.0),
            raw.vars.get("--dy").copied().unwrap_or(0.0),
            raw.vars.get("--r").copied().unwrap_or(0.0),
        ),
    })
}

/// The cell a piece gets in the sheet, in device pixels.
fn cell(at: Rect, scale: f32) -> (u32, u32) {
    (
        (at.w * scale).ceil().max(1.0) as u32,
        (at.h * scale).ceil().max(1.0) as u32,
    )
}

/// Turns the file's tree into nodes, adding each leaf to `pieces`.
fn grow(raw: &[Raw], look: &Look, pieces: &mut Vec<Piece>) -> Vec<Node> {
    let mut nodes = Vec::new();
    for item in raw {
        match item {
            Raw::Leaf { x, y, w, h, svg } => {
                let (cw, ch) = cell(
                    Rect {
                        x: *x,
                        y: *y,
                        w: *w,
                        h: *h,
                    },
                    look.scale,
                );
                // The sheet's cell is whole pixels, so the picture is
                // drawn into exactly the area it covers.
                let at = Rect {
                    x: *x,
                    y: *y,
                    w: cw as f32 / look.scale,
                    h: ch as f32 / look.scale,
                };
                pieces.push(Piece {
                    at,
                    svg: svg.clone(),
                });
                nodes.push(Node::Leaf {
                    at,
                    picture: pieces.len() - 1,
                });
            }
            Raw::Group {
                m,
                anim,
                clip,
                kids,
            } => {
                let anim = anim.as_deref().and_then(anim_of);
                // Art that stays still shows a falling piece where it
                // starts, above the scene's edge: leave it out.
                if look.still && anim.is_some_and(|a| a.kind == Kind::Fall) {
                    continue;
                }
                nodes.push(Node::Group(Group {
                    matrix: *m,
                    anim,
                    clip: *clip,
                    kids: grow(kids, look, pieces),
                }));
            }
        }
    }
    nodes
}

/// The tree and the pieces it needs drawn.
pub struct Sketch {
    pub w: f32,
    pub h: f32,
    pub tree: Vec<Node>,
    pub confetti: Vec<Node>,
    pub pieces: Vec<Piece>,
    sky: [String; 2],
}

impl RawScene {
    pub fn sketch(&self, look: &Look, with_confetti: bool) -> Sketch {
        let mut pieces = Vec::new();
        let tree = grow(&self.tree, look, &mut pieces);
        let confetti = if with_confetti {
            grow(&self.confetti, look, &mut pieces)
        } else {
            Vec::new()
        };
        let sky = if look.dark {
            &self.sky.dark
        } else {
            &self.sky.light
        };
        let colour = |at: usize| sky.get(at).cloned().unwrap_or_else(|| "#888".into());
        Sketch {
            w: self.w,
            h: self.h,
            tree,
            confetti,
            pieces,
            sky: [colour(0), colour(1)],
        }
    }
}

/// Where each cell goes in a sheet no wider than `limit`, shelf by shelf,
/// tallest first, and the sheet's size. A cell wider than the limit makes
/// the sheet that wide.
pub fn pack(sizes: &[(u32, u32)], limit: u32) -> (Vec<(u32, u32)>, u32, u32) {
    const GAP: u32 = 1;
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(sizes[i].1));
    let width = sizes
        .iter()
        .map(|s| s.0 + GAP)
        .max()
        .unwrap_or(1)
        .max(limit);
    let mut places = vec![(0, 0); sizes.len()];
    let (mut x, mut y, mut shelf) = (0, 0, 0);
    for i in order {
        let (w, h) = sizes[i];
        if x + w + GAP > width && x > 0 {
            x = 0;
            y += shelf + GAP;
            shelf = 0;
        }
        places[i] = (x, y);
        x += w + GAP;
        shelf = shelf.max(h);
    }
    (places, width, y + shelf + GAP)
}

/// A drawn-to-be sheet: its SVG, its size and each cell's place and size.
pub struct Sheet {
    pub svg: String,
    pub width: u32,
    pub height: u32,
    pub cells: Vec<(u32, u32, u32, u32)>,
}

/// The SVG of the sheet: one nested picture per cell, cut to its cell.
pub fn sheet(sketch: &Sketch, look: &Look) -> Sheet {
    let sizes: Vec<(u32, u32)> = sketch
        .pieces
        .iter()
        .map(|p| cell(p.at, look.scale))
        .collect();
    let (places, width, height) = pack(&sizes, 1024);
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" viewBox=\"0 0 {width} {height}\">"
    );
    let mut cells = Vec::new();
    for ((piece, (cw, ch)), (px, py)) in sketch.pieces.iter().zip(&sizes).zip(&places) {
        let body = paint(&piece.svg, sketch, look);
        svg.push_str(&format!(
            "<svg x=\"{px}\" y=\"{py}\" width=\"{cw}\" height=\"{ch}\" viewBox=\"{} {} {} {}\">{body}</svg>",
            piece.at.x,
            piece.at.y,
            *cw as f32 / look.scale,
            *ch as f32 / look.scale,
        ));
        cells.push((*px, *py, *cw, *ch));
    }
    svg.push_str("</svg>");
    Sheet {
        svg,
        width,
        height,
        cells,
    }
}

/// A piece's SVG in the colours of the style: the sky follows the
/// scheme, and a dark scheme outlines the penguin's body so it stands off
/// the night.
fn paint(svg: &str, sketch: &Sketch, look: &Look) -> String {
    let outline = if look.dark {
        "stroke=\"#fff\" stroke-opacity=\".34\" stroke-width=\"5\""
    } else {
        ""
    };
    svg.replace("var(--sky-2)", &sketch.sky[1])
        .replace("var(--sky)", &sketch.sky[0])
        .replace("class=\"pbody\"", outline)
}

/// What a front end does with the art. [`walk`] calls it in drawing order,
/// with every [`Painter::enter`] matched by a [`Painter::leave`].
pub trait Painter {
    /// Opens a group: its matrix, then its clip, then the pose around the
    /// animation's origin, then the pose's opacity. The pose is none for a
    /// group that stands still.
    fn enter(&mut self, group: &Group, pose: Option<Pose>);
    fn picture(&mut self, picture: usize, at: Rect);
    fn leave(&mut self, group: &Group, pose: Option<Pose>);
}

/// Hands `nodes` to `painter` as they stand at `seconds` into the motion,
/// or at rest for none.
pub fn walk(nodes: &[Node], seconds: Option<f64>, painter: &mut impl Painter) {
    for node in nodes {
        match node {
            Node::Leaf { at, picture } => painter.picture(*picture, *at),
            Node::Group(group) => {
                let pose = match (&group.anim, seconds) {
                    (Some(anim), Some(s)) => Some(anim.pose(s)),
                    _ => None,
                };
                // A piece that faded out and has not begun again has
                // nothing to draw.
                if pose.is_some_and(|pose| pose.opacity <= 0.002) {
                    continue;
                }
                painter.enter(group, pose);
                walk(&group.kids, seconds, painter);
                painter.leave(group, pose);
            }
        }
    }
}

/// A matrix as SVG writes one: `x' = a x + c y + e`, `y' = b x + d y + f`.
pub type Matrix = [f64; 6];

const UNMOVED: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `inner` first, then `outer`.
fn both(outer: Matrix, inner: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = outer;
    let [p, q, r, s, t, u] = inner;
    [
        a * p + c * q,
        b * p + d * q,
        a * r + c * s,
        b * r + d * s,
        a * t + c * u + e,
        b * t + d * u + f,
    ]
}

/// A pose around its animation's origin.
fn posed(pose: Pose, origin: (f32, f32)) -> Matrix {
    let (ox, oy) = (f64::from(origin.0), f64::from(origin.1));
    let (sin, cos) = pose.rot.to_radians().sin_cos();
    let turned = [
        cos * pose.sx,
        sin * pose.sx,
        -sin * pose.sy,
        cos * pose.sy,
        ox + pose.tx,
        oy + pose.ty,
    ];
    both(turned, [1.0, 0.0, 0.0, 1.0, -ox, -oy])
}

/// One step of a frame, for a front end that draws from a plain list. The
/// matrices are whole: each places its picture or clip in the scene, not
/// in the group around it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Picture {
        picture: usize,
        at: Rect,
        matrix: Matrix,
    },
    /// Everything up to the matching [`Step::Close`] is cut to the ellipse
    /// (centre and radii) and drawn together at `opacity`.
    Open {
        clip: Option<([f32; 4], Matrix)>,
        opacity: f64,
    },
    Close,
}

/// The painter that writes a frame down as [`Step`]s.
struct Listing {
    steps: Vec<Step>,
    matrices: Vec<Matrix>,
}

impl Listing {
    fn matrix(&self) -> Matrix {
        self.matrices.last().copied().unwrap_or(UNMOVED)
    }

    /// Whether a group needs steps of its own around its contents.
    fn wraps(group: &Group, pose: Option<Pose>) -> bool {
        group.clip.is_some() || pose.is_some_and(|pose| pose.opacity < 0.999)
    }
}

impl Painter for Listing {
    fn enter(&mut self, group: &Group, pose: Option<Pose>) {
        let mut matrix = self.matrix();
        if let Some(own) = group.matrix {
            matrix = both(matrix, own.map(f64::from));
        }
        if Listing::wraps(group, pose) {
            self.steps.push(Step::Open {
                clip: group.clip.map(|clip| (clip, matrix)),
                opacity: pose.map_or(1.0, |pose| pose.opacity),
            });
        }
        if let (Some(anim), Some(pose)) = (&group.anim, pose) {
            matrix = both(matrix, posed(pose, anim.origin));
        }
        self.matrices.push(matrix);
    }

    fn picture(&mut self, picture: usize, at: Rect) {
        let matrix = self.matrix();
        self.steps.push(Step::Picture {
            picture,
            at,
            matrix,
        });
    }

    fn leave(&mut self, group: &Group, pose: Option<Pose>) {
        self.matrices.pop();
        if Listing::wraps(group, pose) {
            self.steps.push(Step::Close);
        }
    }
}

impl Sketch {
    /// One frame as a list: the scene `seconds` into its motion, or at
    /// rest for none, with the confetti over it while a burst runs.
    pub fn steps(&self, seconds: Option<f64>, burst: Option<f64>) -> Vec<Step> {
        let mut listing = Listing {
            steps: Vec::new(),
            matrices: Vec::new(),
        };
        walk(&self.tree, seconds, &mut listing);
        if let Some(since) = burst.filter(|&since| play::bursting(since)) {
            walk(&self.confetti, Some(since), &mut listing);
        }
        listing.steps
    }
}

/// The scene drawn for `holiday`, or none when its file does not read,
/// which a test rules out.
pub fn scene(holiday: Holiday) -> Option<RawScene> {
    serde_json::from_str(match holiday {
        Holiday::Christmas => include_str!("../../data/seasonal/christmas.json"),
        Holiday::NewYear => include_str!("../../data/seasonal/newyear.json"),
        Holiday::LunarNewYear => include_str!("../../data/seasonal/lunar.json"),
        Holiday::Valentines => include_str!("../../data/seasonal/valentine.json"),
        Holiday::Easter => include_str!("../../data/seasonal/easter.json"),
        Holiday::Halloween => include_str!("../../data/seasonal/halloween.json"),
    })
    .map_err(|err| tracing::warn!(?holiday, error = %err, "no seasonal art"))
    .ok()
}

/// The hatted mark's picture, [`ICON`] units wide and tall.
pub fn icon(holiday: Holiday) -> &'static str {
    match holiday {
        Holiday::Christmas => include_str!("../../data/seasonal/icon-christmas.svg"),
        Holiday::NewYear => include_str!("../../data/seasonal/icon-newyear.svg"),
        Holiday::LunarNewYear => include_str!("../../data/seasonal/icon-lunar.svg"),
        Holiday::Valentines => include_str!("../../data/seasonal/icon-valentine.svg"),
        Holiday::Easter => include_str!("../../data/seasonal/icon-easter.svg"),
        Holiday::Halloween => include_str!("../../data/seasonal/icon-halloween.svg"),
    }
}

/// The hatted mark's width and height in its own units.
pub const ICON: (i32, i32) = (316, 326);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_pack_without_overlap_inside_the_sheet() {
        let sizes = [
            (100, 50),
            (30, 30),
            (500, 20),
            (70, 40),
            (10, 10),
            (1000, 600),
        ];
        let (places, width, height) = pack(&sizes, 1024);
        for (i, ((x, y), (w, h))) in places.iter().zip(&sizes).enumerate() {
            assert!(x + w <= width && y + h <= height, "cell {i} sticks out");
            for (j, ((x2, y2), (w2, h2))) in places.iter().zip(&sizes).enumerate() {
                if i < j {
                    let apart = x + w <= *x2 || x2 + w2 <= *x || y + h <= *y2 || y2 + h2 <= *y;
                    assert!(apart, "cells {i} and {j} overlap");
                }
            }
        }
    }

    #[test]
    fn a_cell_wider_than_the_limit_widens_the_sheet() {
        let (_, width, _) = pack(&[(3000, 10)], 1024);
        assert!(width >= 3000);
    }

    fn animations(raw: &[Raw], names: &mut Vec<String>) {
        for item in raw {
            if let Raw::Group { anim, kids, .. } = item {
                names.extend(anim.iter().map(|a| a.name.clone()));
                animations(kids, names);
            }
        }
    }

    fn raw_scene() -> RawScene {
        serde_json::from_str(
            r##"{"w":520,"h":300,"sky":{"light":["#111111","#222222"],"dark":["#333333","#444444"]},
              "tree":[{"t":"g","kids":[
                {"t":"l","x":0,"y":0,"w":10.2,"h":5,"svg":"<ellipse fill=\"var(--sky)\" class=\"pbody\"/>"},
                {"t":"g","anim":{"name":"fall","dur":9,"delay":-2,"ease":"linear","iter":"infinite","dir":"normal","fill":"none","origin":[0,0]},
                 "kids":[{"t":"l","x":3,"y":4,"w":6,"h":6,"svg":"<circle/>"}]},
                {"t":"g","anim":{"name":"sway","dur":3.2,"delay":0,"ease":"ease-in-out","iter":"infinite","dir":"alternate","fill":"none","origin":[5,0]},
                 "kids":[{"t":"l","x":3,"y":4,"w":6,"h":6,"svg":"<rect/>"}]}]}],
              "confetti":[{"t":"g","anim":{"name":"burst","dur":1.6,"delay":0.4,"ease":"linear","iter":"1","dir":"normal","fill":"both","origin":[0,0],"vars":{"--dx":10,"--dy":-5,"--r":90}},
                 "kids":[{"t":"l","x":0,"y":0,"w":3,"h":3,"svg":"<rect/>"}]}]}"##,
        )
        .unwrap()
    }

    #[test]
    fn a_scene_file_becomes_nodes_and_pieces() {
        let look = Look {
            dark: false,
            scale: 2.0,
            still: false,
        };
        let sketch = raw_scene().sketch(&look, true);
        assert_eq!(sketch.pieces.len(), 4);
        // A leaf's area grows to whole device pixels.
        assert_eq!(sketch.pieces[0].at.w, 21.0 / 2.0);
        assert_eq!(sketch.confetti.len(), 1);
    }

    #[test]
    fn art_that_stays_still_leaves_out_what_falls() {
        let look = Look {
            dark: false,
            scale: 1.0,
            still: true,
        };
        let sketch = raw_scene().sketch(&look, false);
        assert_eq!(sketch.pieces.len(), 2, "the fall is gone");
        assert!(sketch.confetti.is_empty());
    }

    #[test]
    fn the_sheet_takes_the_sky_and_the_outline_from_the_style() {
        let light = Look {
            dark: false,
            scale: 1.0,
            still: false,
        };
        let dark = Look {
            dark: true,
            ..light.clone()
        };
        let svg = sheet(&raw_scene().sketch(&light, false), &light).svg;
        assert!(svg.contains("fill=\"#111111\"") && !svg.contains("stroke-opacity"));
        let svg = sheet(&raw_scene().sketch(&dark, false), &dark).svg;
        assert!(svg.contains("fill=\"#333333\"") && svg.contains("stroke-opacity"));
    }

    #[test]
    fn every_art_file_reads_and_names_only_known_animations() {
        for holiday in Holiday::ALL {
            let key = holiday.key();
            let scene = scene(holiday).unwrap();
            let look = Look {
                dark: false,
                scale: 1.0,
                still: false,
            };
            let sketch = scene.sketch(&look, true);
            assert!(!sketch.pieces.is_empty(), "{key}");
            let mut names = Vec::new();
            animations(&scene.tree, &mut names);
            animations(&scene.confetti, &mut names);
            for name in names {
                assert!(Kind::named(&name).is_some(), "{key}: {name}");
            }
        }
    }

    /// Where a step's matrix puts a point.
    fn put(m: Matrix, x: f64, y: f64) -> (f64, f64) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[test]
    fn a_frame_at_rest_lists_each_picture_where_it_was_drawn() {
        let look = Look {
            dark: false,
            scale: 1.0,
            still: false,
        };
        let sketch = raw_scene().sketch(&look, true);
        let steps = sketch.steps(None, None);
        assert_eq!(steps.len(), 3, "the confetti waits for a burst");
        for step in steps {
            let Step::Picture { matrix, .. } = step else {
                panic!("nothing at rest is cut or faded: {step:?}");
            };
            assert_eq!(matrix, UNMOVED);
        }
    }

    #[test]
    fn a_moving_frame_carries_the_pose_around_the_origin() {
        let look = Look {
            dark: false,
            scale: 1.0,
            still: false,
        };
        let sketch = raw_scene().sketch(&look, false);
        let steps = sketch.steps(Some(0.0), None);
        // The fall is 2 of its 9 seconds in: 330 units a cycle.
        let Step::Picture { matrix, .. } = steps[1] else {
            panic!("the falling picture")
        };
        assert!((put(matrix, 0.0, 0.0).1 - 330.0 * 2.0 / 9.0).abs() < 1e-6);
        // The sway starts at -13 degrees and turns around (5, 0), which
        // stays where it is.
        let Step::Picture { matrix, .. } = steps[2] else {
            panic!("the swaying picture")
        };
        let (x, y) = put(matrix, 5.0, 0.0);
        assert!((x - 5.0).abs() < 1e-6 && y.abs() < 1e-6);
        let (x, _) = put(matrix, 5.0, 10.0);
        assert!((x - (5.0 + 10.0 * 13f64.to_radians().sin())).abs() < 1e-6);
    }

    #[test]
    fn a_burst_fades_its_pieces_and_ends() {
        let look = Look {
            dark: false,
            scale: 1.0,
            still: false,
        };
        let sketch = raw_scene().sketch(&look, true);
        let late = sketch.steps(Some(1.0), Some(0.4 + 1.6 * 0.95));
        let opened = late.iter().find_map(|step| match step {
            Step::Open { opacity, .. } => Some(*opacity),
            _ => None,
        });
        assert!(opened.is_some_and(|o| o > 0.0 && o < 1.0), "{late:?}");
        assert_eq!(late.last(), Some(&Step::Close));
        assert_eq!(sketch.steps(Some(9.0), Some(play::BURST_SECONDS)).len(), 3);
    }

    #[test]
    fn a_clip_keeps_the_place_of_its_own_group() {
        let raw: RawScene = serde_json::from_str(
            r##"{"w":10,"h":10,"tree":[{"t":"g","m":[2,0,0,2,5,0],"clip":[1,1,1,1],"kids":[
                {"t":"g","m":[1,0,0,1,3,0],"kids":[{"t":"l","x":0,"y":0,"w":1,"h":1,"svg":"<rect/>"}]}]}]}"##,
        )
        .unwrap();
        let look = Look {
            dark: false,
            scale: 1.0,
            still: false,
        };
        let steps = raw.sketch(&look, false).steps(None, None);
        let [
            Step::Open {
                clip: Some((_, clip)),
                ..
            },
            Step::Picture { matrix, .. },
            Step::Close,
        ] = steps[..]
        else {
            panic!("{steps:?}")
        };
        assert_eq!(put(clip, 0.0, 0.0), (5.0, 0.0));
        assert_eq!(put(matrix, 0.0, 0.0), (11.0, 0.0));
    }

    #[test]
    fn every_hatted_mark_has_the_size_the_front_ends_draw() {
        for holiday in Holiday::ALL {
            let (w, h) = ICON;
            assert!(icon(holiday).contains(&format!(" {w} {h}\"")), "{holiday:?}");
        }
    }
}
