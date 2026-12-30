//! Scenes of the library as trees, and the widgets that say what moves in them.
//! Layout: read from the bytes.
use crate::assetlib::{Lib, Res};

pub const CAMERA: u32 = 0x984;
pub const RENDER: u32 = 0x987;

#[derive(Clone, Debug, Default)]
pub struct Effect {
    pub class: String,
    pub props: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub kind: u32,
    /// the last part of its name
    pub name: String,
    pub x: f32,
    pub y: f32,
    /// degrees, clockwise on the screen
    pub rot: f32,
    pub sx: f32,
    pub sy: f32,
    pub px: f32,
    pub py: f32,
    pub enabled: bool,
    pub props: Vec<(String, String)>,
    pub children: Vec<Node>,
    /// a render node's place in the drawing order
    pub order: u32,
    pub effects: Vec<Effect>,
    /// a camera's render target and viewport there (x, y, w, h; -1: the whole)
    pub target: String,
    pub viewport: [f32; 4],
    /// a camera clears its viewport before it draws (read: the engine's camera routine); a few draw over what is there
    pub clear: bool,
    /// a camera's SequenceNumber: cameras draw in ascending order of it (read)
    pub seq: i32,
    /// a group's layouter: 0 none (the default one), 2 grid, 3 overlay, 4 stack; a stack's direction (0 across,
    /// 1 down); a grid's row heights and column widths
    pub lay: u32,
    pub orient: u32,
    pub rows: Vec<f32>,
    pub cols: Vec<f32>,
    /// a stated bounding rectangle (x, y, w, h), which stands for the node and what is below it
    pub brect: Option<[f32; 4]>,
    /// a node of kind 0x985 stands for a composite of the library (a scene piece used many times): its name
    pub composite: String,
}

#[derive(Clone, Debug)]
pub struct Widget {
    pub name: String,
    pub class: String,
    pub props: Vec<(String, String)>,
}

/// One property of one node or widget as an animation moves it (the scene's third list; layout read from the
/// engine's reader).
#[derive(Clone, Debug)]
pub struct Channel {
    /// the stored path: "/Scene2D:<scene>/Group2D:A/RenderNode2D:B", ".../WidgetCollection:Widgets/.../Widget:Name"
    pub path: String,
    /// 50 rotation, 51 scale, 52 position, 53 rendering enabled, 54 alpha, 55 an effect's, 100 a widget's (by name)
    pub prop_id: u32,
    pub prop: String,
    /// 1 the value, 2 x, 3 y, 5..8 colour
    pub comps: Vec<u32>,
    /// 0 step, 1 linear, 2 spline, 3 Bezier, 4 ease
    pub interp: u32,
    /// (direction, function, amplitude)
    pub ease: Option<(u32, u32, f32)>,
    pub keys: Vec<(f32, Vec<f32>)>,
    pub bezier: Vec<(f32, Vec<f32>)>,
}

#[derive(Clone, Debug)]
pub struct Scene {
    #[allow(dead_code)] // read through Debug, by `ihu-dim tree`
    pub name: String,
    pub root: Node,
    pub widgets: Vec<Widget>,
    /// animation item name -> what it moves in this scene
    pub anims: Vec<(String, Vec<Channel>)>,
}

pub fn prop<'a>(p: &'a [(String, String)], key: &str) -> Option<&'a str> {
    p.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn last(name: &str) -> &str {
    name.rsplit('#').next().unwrap_or(name)
}

struct Item<'a> {
    lib: &'a Lib,
    d: &'a [u8],
}

impl Item<'_> {
    fn u(&self, o: usize) -> Res<u32> {
        self.d
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or(format!("a scene is cut short at {o:#x}"))
    }
    fn f(&self, o: usize) -> Res<f32> {
        self.u(o).map(f32::from_bits)
    }
    fn text(&self, o: usize) -> String {
        let Some(n) = self
            .d
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
        else {
            return String::new();
        };
        self.d
            .get(o + 2..o + 1 + n)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    }
    fn list(&self, o: u32) -> Vec<usize> {
        let o = o as usize;
        if o == 0 || o == 0xffff_ffff || o + 8 > self.d.len() {
            return vec![];
        }
        let count = self.u(o + 4).unwrap_or(0) as usize;
        if count > 5000 || o + 8 + 4 * count > self.d.len() {
            return vec![];
        }
        (0..count)
            .filter_map(|i| self.u(o + 8 + 4 * i).ok().map(|v| v as usize))
            .collect()
    }
    fn props(&self, o: u32) -> Vec<(String, String)> {
        let o = o as usize;
        if o == 0 || o == 0xffff_ffff || o + 4 > self.d.len() {
            return vec![];
        }
        let count = self.u(o).unwrap_or(0) as usize;
        if count > 200 {
            return vec![];
        }
        (0..count)
            .filter_map(|i| {
                Some((
                    self.lib.name(self.u(o + 4 + 8 * i).ok()?),
                    self.text(self.u(o + 8 + 8 * i).ok()? as usize),
                ))
            })
            .collect()
    }
    /// a sequence of keys: size, interpolation, periodic, count, offsets of the keys
    fn keys(&self, o: usize) -> (u32, Vec<(f32, Vec<f32>)>) {
        let (Ok(interp), Ok(count)) = (self.u(o + 4), self.u(o + 12)) else {
            return (0, vec![]);
        };
        let mut keys = vec![];
        for i in 0..(count as usize).min(2000) {
            let Ok(k) = self.u(o + 16 + 4 * i) else { break };
            let k = k as usize;
            let (Ok(t), Ok(ty), Ok(n)) = (self.u(k), self.u(k + 4), self.u(k + 8)) else {
                break;
            };
            let mut vals = vec![];
            for j in 0..(n as usize).min(8) {
                let Ok(raw) = self.u(k + 12 + 4 * j) else {
                    break;
                };
                vals.push(match ty {
                    1 => f32::from_bits(raw),
                    2 => raw as i32 as f32,
                    3 => f32::from(raw as u8 != 0),
                    _ => raw as f32,
                });
            }
            keys.push((t as i32 as f32, vals));
        }
        (interp, keys)
    }
    fn channel(&self, c: usize) -> Res<Channel> {
        let curve = self.u(c + 0x1c)? as usize;
        let first = |o: u32| self.list(o).first().copied();
        let (interp, keys) = first(self.u(curve)?)
            .map(|o| self.keys(o))
            .unwrap_or_default();
        let bezier = first(self.u(curve + 4)?)
            .map(|o| self.keys(o).1)
            .unwrap_or_default();
        let ease = match (self.u(curve + 8)?, self.u(curve + 12)?, self.u(curve + 16)?) {
            (0xffff_ffff, ..) => None,
            (d, f, p) => Some((
                d,
                f,
                if p == 0xffff_ffff {
                    0.0
                } else {
                    self.f(p as usize + 4).unwrap_or(0.0)
                },
            )),
        };
        Ok(Channel {
            path: self.text(self.u(c + 0x18)? as usize),
            prop_id: self.u(c + 0x0c)?,
            prop: self.lib.name(self.u(c + 8)?),
            comps: self
                .list(self.u(c + 0x14)?)
                .iter()
                .map(|v| *v as u32)
                .collect(),
            interp,
            ease,
            keys,
            bezier,
        })
    }
    fn node(&self, o: usize, depth: u32) -> Res<Node> {
        if depth > 40 {
            return Err("a scene is nested too deep".into());
        }
        let kind = self.u(o)?;
        let mut n = Node {
            kind,
            name: last(&self.lib.name(self.u(o + 4)?)).to_string(),
            x: self.f(o + 8)?,
            y: self.f(o + 12)?,
            rot: self.f(o + 16)?,
            sx: self.f(o + 20)?,
            sy: self.f(o + 24)?,
            px: self.f(o + 0x1c)?,
            py: self.f(o + 0x20)?,
            enabled: self.u(o + 0x34)? == 1,
            ..Node::default()
        };
        n.props = self.props(self.u(o + 0x3c)?);
        n.props.extend(self.props(self.u(o + 0x40)?));
        match kind {
            CAMERA => {
                n.target = self.lib.name(self.u(o + 0x48)?);
                for i in 0..4 {
                    n.viewport[i] = self.f(o + 0x4c + 4 * i)?;
                }
                n.clear = self.u(o + 0x6c).unwrap_or(1) & 0xff != 0;
                n.seq = self.u(o + 0x84).unwrap_or(0) as i32;
            }
            RENDER => {
                n.order = self.u(o + 0x48)? & 0xff; // a byte in the engine
                for e in self.list(self.u(o + 0x50)?) {
                    n.effects.push(Effect {
                        class: self.lib.name(self.u(e + 12)?),
                        props: self.props(self.u(e + 16)?),
                    });
                }
            }
            _ => {}
        }
        if let (Ok(w), Ok(h)) = (self.f(o + 0x2c), self.f(o + 0x30)) {
            if w != -1.0 || h != -1.0 {
                n.brect = Some([self.f(o + 0x24)?, self.f(o + 0x28)?, w, h]);
            }
        }
        if n.kind == 0x985 {
            // +0x48: the node's own path, +0x4c: the composite's (both texts with a length before them)
            n.composite = self
                .text(self.u(o + 0x4c).unwrap_or(0) as usize)
                .trim_end_matches('\0')
                .to_string();
        }
        if n.kind == 0x986 {
            let b = self.u(o + 0x4c).unwrap_or(0xffff_ffff) as usize;
            if b != 0xffff_ffff && b != 0 {
                n.lay = self.u(b + 12).unwrap_or(0);
                if n.lay == 4 {
                    n.orient = self.u(b + 16).unwrap_or(0);
                }
                if n.lay == 2 {
                    let specs = |p: usize| -> Vec<f32> {
                        (0..self.u(p).unwrap_or(0).min(64) as usize)
                            .filter_map(|i| self.f(p + 4 + 4 * i).ok())
                            .collect()
                    };
                    n.rows = specs(self.u(b + 20).unwrap_or(0) as usize);
                    n.cols = specs(self.u(b + 28).unwrap_or(0) as usize);
                }
                if n.lay > 4 {
                    n.lay = 0;
                }
            }
        }
        for k in self.list(self.u(o + 0x44)?) {
            if k + 0x54 <= self.d.len() {
                n.children.push(self.node(k + 4, depth + 1)?);
            }
        }
        Ok(n)
    }
}

pub fn load(lib: &Lib, ty: u32, name: &str) -> Res<Scene> {
    let d = lib
        .item(ty, name)
        .ok_or(format!("no scene {name} in the library"))?;
    let it = Item { lib, d };
    let root = it.node(4, 0)?;
    let mut widgets = vec![];
    for w in it.list(it.u(4 + 0x48)?) {
        widgets.push(Widget {
            name: last(&lib.name(it.u(w + 8)?)).to_string(),
            class: lib.name(it.u(w + 12)?),
            props: it.props(it.u(w + 16)?),
        });
    }
    let mut anims = vec![];
    for e in it.list(it.u(4 + 0x4c).unwrap_or(0)) {
        let (Ok(n), Ok(l)) = (it.u(e), it.u(e + 4)) else {
            continue;
        };
        let name = it
            .text(n as usize)
            .trim_end_matches('\0')
            .trim_start_matches("/Animation:")
            .to_string();
        anims.push((
            name,
            it.list(l)
                .into_iter()
                .filter_map(|c| it.channel(c).ok())
                .collect(),
        ));
    }
    let mut sc = Scene {
        name: name.to_string(),
        root,
        widgets,
        anims,
    };
    if ty == 0x981 {
        let mut more = vec![];
        expand(
            lib,
            &mut sc.root,
            &format!("/Scene2D:{name}"),
            "",
            0,
            &mut more,
        );
        sc.widgets.extend(more);
    }
    Ok(sc)
}

/// Every use of a composite gets the composite's nodes below it and the composite's widgets, named
/// "<the node's name>/<the widget's name>", with their node paths made paths of this scene. (Inferred from the
/// data: the program names such a widget by the node and the widget; that it copies the nodes is the only way the
/// library's eleven app rows can differ.)
fn expand(
    lib: &Lib,
    n: &mut Node,
    path: &str,
    prefix: &str,
    depth: u32,
    widgets: &mut Vec<Widget>,
) {
    for c in &mut n.children {
        let here = format!("{path}/Node:{}", c.name);
        let mut pre = prefix.to_string();
        if !c.composite.is_empty() && depth < 6 {
            let Some((_, cname)) = c.composite.trim_start_matches('/').split_once(':') else {
                continue;
            };
            let Ok(comp) = load(lib, 0x982, cname) else {
                continue;
            };
            c.children = comp.root.children;
            pre = format!("{prefix}{}/", c.name);
            for w in comp.widgets {
                let props =
                    w.props
                        .into_iter()
                        .map(|(k, v)| match v.strip_prefix(c.composite.as_str()) {
                            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                                (k, format!("{here}{rest}"))
                            }
                            _ => (k, v),
                        });
                widgets.push(Widget {
                    name: format!("{pre}{}", w.name),
                    class: w.class,
                    props: props.collect(),
                });
            }
        }
        expand(lib, c, &here, &pre, depth + 1, widgets);
    }
}

/// "/Scene2D:<scene>/Group2D:A/RenderNode2D:B" -> (scene, ["A", "B"])
pub fn split_path(path: &str) -> Option<(String, Vec<String>)> {
    let mut parts = path.trim_start_matches('/').split('/');
    let scene = parts.next()?.split_once(':')?.1.to_string();
    Some((
        scene,
        parts
            .filter_map(|p| p.split_once(':').map(|(_, n)| last(n).to_string()))
            .collect(),
    ))
}

impl Node {
    /// the node a widget's path names, below this one
    pub fn find(&mut self, path: &[String]) -> Option<&mut Node> {
        match path.split_first() {
            None => Some(self),
            Some((first, rest)) => self
                .children
                .iter_mut()
                .find(|c| c.name == *first)?
                .find(rest),
        }
    }
}
