//! The seasonal art: a tree of moving groups and static pictures, made
//! by `scripts/seasonal-art.mjs` from the approved mockup, and the
//! textures its pictures are drawn to.
//!
//! Each static run of shapes (a leaf) is a piece of SVG. All of a tree's
//! leaves go into one SVG sheet, drawn once through gdk-pixbuf (glycin)
//! on a thread of its own, and cut into one texture each, so the sheet
//! is dropped at once and only the textures stay. The app moves the
//! groups and draws the textures in `snapshot`; no web view takes part.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use serde::Deserialize;

use super::anim::{Anim, Ease, Kind};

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

/// A garland file: the strip drawn for a width of 272 and one of 360.
#[derive(Debug, Deserialize)]
pub struct RawGarlands {
    #[serde(rename = "272")]
    narrow: RawGarland,
    #[serde(rename = "360")]
    wide: RawGarland,
}

#[derive(Debug, Deserialize)]
struct RawGarland {
    w: f32,
    h: f32,
    tree: Vec<Raw>,
}

impl RawGarlands {
    /// The strip drawn for the nearest width, as a scene.
    pub fn for_width(self, width: f32) -> RawScene {
        let pick = if width > 316.0 {
            self.wide
        } else {
            self.narrow
        };
        RawScene {
            w: pick.w,
            h: pick.h,
            sky: Sky::default(),
            tree: pick.tree,
            confetti: Vec::new(),
        }
    }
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
    /// A texture, by its place in [`Art::textures`], and where it goes.
    Leaf {
        at: Rect,
        texture: usize,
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

/// The drawn art.
pub struct Art {
    pub w: f32,
    pub h: f32,
    pub tree: Vec<Node>,
    pub confetti: Vec<Node>,
    pub textures: Vec<gdk::Texture>,
    /// The device pixels to a unit of art the textures were drawn at.
    pub scale: f32,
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
                    texture: pieces.len() - 1,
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
        for key in [
            "christmas",
            "newyear",
            "lunar",
            "valentine",
            "easter",
            "halloween",
        ] {
            let text = std::fs::read_to_string(format!("data/seasonal/{key}.json")).unwrap();
            let scene: RawScene = serde_json::from_str(&text).unwrap();
            let look = Look {
                dark: false,
                scale: 1.0,
                still: false,
            };
            let sketch = scene.sketch(&look, true);
            assert!(!sketch.pieces.is_empty(), "{key}");
            let garlands =
                std::fs::read_to_string(format!("data/seasonal/{key}-garland.json")).unwrap();
            let garlands: RawGarlands = serde_json::from_str(&garlands).unwrap();
            assert!(
                !garlands
                    .for_width(272.0)
                    .sketch(&look, false)
                    .pieces
                    .is_empty()
            );
            let mut names = Vec::new();
            animations(&scene.tree, &mut names);
            animations(&scene.confetti, &mut names);
            for name in names {
                assert!(Kind::named(&name).is_some(), "{key}: {name}");
            }
        }
    }
}
