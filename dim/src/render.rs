//! Drawing: scenes through their cameras into render targets, render targets as pictures in other scenes, and the
//! windows of the 12-inch display over each other. Everything is done in software, on premultiplied colour.
//!
//! Read from the assets: positions, pivots, turning, order numbers, cameras, viewports, windows and their layers.
//! Inferred, and marked where used: a higher order number is drawn earlier (further back); a higher layer is in
//! front; a node's matrix is move(x, y) x turn x scale x move(pivot).
use crate::assetlib::{Lib, Res, BITMAP, COMPOSITE, SCENE, TARGET};
use crate::bitmap::{self, Image};
use crate::scene::{self, prop, Node, Scene, CAMERA, RENDER};
use std::collections::HashMap;
use std::rc::Rc;

/// x' = a x + c y + e, y' = b x + d y + f
#[derive(Clone, Copy, Debug)]
pub struct Mat(pub [f32; 6]);

impl Mat {
    pub const ONE: Mat = Mat([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub fn shift(x: f32, y: f32) -> Mat {
        Mat([1.0, 0.0, 0.0, 1.0, x, y])
    }
    pub fn then(self, inner: Mat) -> Mat {
        let (m, n) = (self.0, inner.0);
        Mat([
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ])
    }
    pub fn at(self, x: f32, y: f32) -> (f32, f32) {
        let m = self.0;
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }
    fn inverse(self) -> Option<Mat> {
        let m = self.0;
        let det = m[0] * m[3] - m[1] * m[2];
        if det.abs() < 1e-9 {
            return None;
        }
        let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
        Some(Mat([
            a,
            b,
            c,
            d,
            -(a * m[4] + c * m[5]),
            -(b * m[4] + d * m[5]),
        ]))
    }
    fn plain_shift(self) -> Option<(i32, i32)> {
        let m = self.0;
        (m[0] == 1.0
            && m[1] == 0.0
            && m[2] == 0.0
            && m[3] == 1.0
            && m[4].fract() == 0.0
            && m[5].fract() == 0.0)
            .then_some((m[4] as i32, m[5] as i32))
    }
}

fn local(n: &Node) -> Mat {
    let (s, c) = n.rot.to_radians().sin_cos();
    Mat([c * n.sx, s * n.sx, -s * n.sy, c * n.sy, n.x, n.y]).then(Mat::shift(n.px, n.py))
}

#[derive(Clone, Copy)]
struct Clip {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

/// The four blend factors of an effect: colour source and destination, alpha source and destination. The numbers
/// are the library's; their meaning is inferred from how the scenes use them (0 zero, 1 one, 2 and 3 the source's
/// colour and its rest to one, 4 and 5 the source's alpha, 6 and 7 the destination's colour, 8 and 9 its alpha).
/// What an effect does not state is 4, 5, 1, 0 (inferred: these four values are never stated in their place).
#[derive(Clone, Copy, Debug)]
pub struct Blend(pub [u8; 4]);

impl Blend {
    pub const PLAIN: Blend = Blend([4, 5, 1, 0]);
    /// colour that is already multiplied by its alpha, over what is there (a finished window on the screen)
    pub const OVER: Blend = Blend([1, 5, 1, 5]);
    pub fn of(props: &[(String, String)]) -> Blend {
        let mut b = Blend::PLAIN;
        for (i, k) in [
            "ColorBlendFactorSrc",
            "ColorBlendFactorDst",
            "AlphaBlendFactorSrc",
            "AlphaBlendFactorDst",
        ]
        .iter()
        .enumerate()
        {
            if let Some(v) = prop(props, k).and_then(|v| v.parse().ok()) {
                b.0[i] = v;
            }
        }
        b
    }
}

fn factor(code: u8, cs: f32, a_s: f32, cd: f32, ad: f32) -> f32 {
    match code {
        0 => 0.0,
        1 => 1.0,
        2 => cs,
        3 => 1.0 - cs,
        4 => a_s,
        5 => 1.0 - a_s,
        6 => cd,
        7 => 1.0 - cd,
        8 => ad,
        9 => 1.0 - ad,
        13 => a_s.min(1.0 - ad),
        _ => 1.0,
    }
}

/// `src` onto `dst` through `m`, times a colour, inside `clip`; `mask`: the coverage of each pixel of dst
fn blit(
    dst: &mut Image,
    src: &Image,
    m: Mat,
    tint: [f32; 4],
    blend: Blend,
    clip: Clip,
    mask: Option<&[f32]>,
) {
    let (x0, y0, x1, y1) = (
        clip.x0.max(0),
        clip.y0.max(0),
        clip.x1.min(dst.w as i32),
        clip.y1.min(dst.h as i32),
    );
    let b = blend.0;
    let over = |d: &mut [f32; 4], s: [f32; 4], k: f32| {
        let s = [
            s[0] * tint[0],
            s[1] * tint[1],
            s[2] * tint[2],
            s[3] * tint[3] * k,
        ];
        let (a_s, ad) = (s[3], d[3]);
        let mut out = [0.0; 4];
        for i in 0..3 {
            out[i] = (s[i] * factor(b[0], s[i], a_s, d[i], ad)
                + d[i] * factor(b[1], s[i], a_s, d[i], ad))
            .clamp(0.0, 1.0);
        }
        out[3] = (a_s * factor(b[2], a_s, a_s, ad, ad) + ad * factor(b[3], a_s, a_s, ad, ad))
            .clamp(0.0, 1.0);
        *d = out;
    };
    if let Some((dx, dy)) = m.plain_shift() {
        for sy in 0..src.h as i32 {
            let y = sy + dy;
            if y < y0 || y >= y1 {
                continue;
            }
            for sx in (x0 - dx).max(0)..(x1 - dx).min(src.w as i32) {
                let s = src.px[sy as usize * src.w + sx as usize];
                {
                    let i = y as usize * dst.w + (sx + dx) as usize;
                    over(&mut dst.px[i], s, mask.map_or(1.0, |k| k[i]));
                }
            }
        }
        return;
    }
    let Some(inv) = m.inverse() else { return };
    let (w, h) = (src.w as f32, src.h as f32);
    let corners = [m.at(0.0, 0.0), m.at(w, 0.0), m.at(0.0, h), m.at(w, h)];
    let bx0 = corners.iter().map(|c| c.0).fold(f32::MAX, f32::min).floor() as i32;
    let bx1 = corners.iter().map(|c| c.0).fold(f32::MIN, f32::max).ceil() as i32;
    let by0 = corners.iter().map(|c| c.1).fold(f32::MAX, f32::min).floor() as i32;
    let by1 = corners.iter().map(|c| c.1).fold(f32::MIN, f32::max).ceil() as i32;
    let get = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= src.w as i32 || y >= src.h as i32 {
            [0.0; 4]
        } else {
            src.px[y as usize * src.w + x as usize]
        }
    };
    for y in by0.max(y0)..by1.min(y1) {
        for x in bx0.max(x0)..bx1.min(x1) {
            // the pixel's middle, in the picture
            let (u, v) = inv.at(x as f32 + 0.5, y as f32 + 0.5);
            let (u, v) = (u - 0.5, v - 0.5);
            if u <= -1.0 || v <= -1.0 || u >= w || v >= h {
                continue;
            }
            let (iu, iv) = (u.floor(), v.floor());
            let (fu, fv) = (u - iu, v - iv);
            let (iu, iv) = (iu as i32, iv as i32);
            let (p00, p10, p01, p11) = (
                get(iu, iv),
                get(iu + 1, iv),
                get(iu, iv + 1),
                get(iu + 1, iv + 1),
            );
            let mut s = [0.0; 4];
            for k in 0..4 {
                s[k] = (p00[k] * (1.0 - fu) + p10[k] * fu) * (1.0 - fv)
                    + (p01[k] * (1.0 - fu) + p11[k] * fu) * fv;
            }
            {
                let i = y as usize * dst.w + x as usize;
                over(&mut dst.px[i], s, mask.map_or(1.0, |k| k[i]));
            }
        }
    }
}

struct Target {
    class: String,
    props: Vec<(String, String)>,
    cameras: Vec<String>,
}

pub struct Stage {
    pub lib: Lib,
    pub scenes: HashMap<String, Scene>,
    bitmaps: HashMap<String, Option<Rc<Image>>>,
    targets: HashMap<String, Target>,
    /// the frame's finished render targets
    done: HashMap<String, Rc<Image>>,
    /// a picture from outside for a render target or a bitmap name (the video, an app's picture)
    pub given: HashMap<String, Rc<Image>>,
    /// what was left out, once each
    pub notes: std::collections::BTreeSet<String>,
    pub fonts: crate::text::Fonts,
    /// the scenes the display's state machine shows now, by the last part of their names; None: all
    pub shown: Option<std::collections::HashSet<String>>,
    /// Render targets kept from earlier frames with the key of what they were drawn from: a target whose scenes
    /// (and the targets those draw) are as they were is not drawn again. Most of the screen stands still.
    kept: HashMap<String, (u64, Rc<Image>)>,
    keys: HashMap<String, u64>,
    key_busy: std::collections::HashSet<String>,
    scene_keys: HashMap<String, (u64, Vec<String>)>,
    /// how many render targets the last frame drew anew
    pub drawn: usize,
    /// the map shows: the video layer lies behind all windows and the windows are drawn over the given picture
    pub video: Option<Rc<Image>>,
}

fn nums(text: &str) -> Vec<f32> {
    text.split(',')
        .filter_map(|t| t.trim().parse().ok())
        .collect()
}

impl Stage {
    /// `fonts`: the library with the fonts (another partition of the display); without it no text is drawn
    pub fn new(lib: Lib, fonts: Option<Lib>) -> Res<Stage> {
        let mut st = Stage {
            fonts: crate::text::Fonts::new(fonts),
            lib,
            scenes: HashMap::new(),
            bitmaps: HashMap::new(),
            targets: HashMap::new(),
            done: HashMap::new(),
            given: HashMap::new(),
            notes: Default::default(),
            shown: None,
            video: None,
            kept: HashMap::new(),
            keys: HashMap::new(),
            key_busy: Default::default(),
            scene_keys: HashMap::new(),
            drawn: 0,
        };
        for ty in [SCENE, COMPOSITE] {
            let names: Vec<String> = st.lib.names_of(ty).iter().map(|s| s.to_string()).collect();
            for name in names {
                match scene::load(&st.lib, ty, &name) {
                    Ok(s) => {
                        st.scenes.insert(name, s);
                    }
                    Err(e) => {
                        st.notes.insert(format!("scene {name} not read: {e}"));
                    }
                }
            }
        }
        let names: Vec<String> = st
            .lib
            .names_of(TARGET)
            .iter()
            .map(|s| s.to_string())
            .collect();
        for name in names {
            let d = st.lib.item(TARGET, &name).unwrap();
            let u = |o: usize| {
                d.get(o..o + 4)
                    .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                    .unwrap_or(0)
            };
            let text = |o: usize| {
                let n = d
                    .get(o..o + 2)
                    .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
                    .unwrap_or(0);
                d.get(o + 2..o + 1 + n)
                    .map(|b| String::from_utf8_lossy(b).into_owned())
                    .unwrap_or_default()
            };
            let mut props = vec![];
            let count = u(0x20) as usize;
            for i in 0..count.min(64) {
                props.push((st.lib.name(u(0x24 + 8 * i)), text(u(0x28 + 8 * i) as usize)));
            }
            let lo = u(0x1c) as usize;
            let cameras = (0..(u(lo + 4) as usize).min(64))
                .map(|i| text(u(lo + 8 + 4 * i) as usize))
                .collect();
            st.targets.insert(
                name,
                Target {
                    class: st.lib.name(u(12)),
                    props,
                    cameras,
                },
            );
        }
        Ok(st)
    }

    fn bitmap(&mut self, name: &str) -> Option<Rc<Image>> {
        if let Some(g) = self.given.get(name) {
            return Some(g.clone());
        }
        if !self.bitmaps.contains_key(name) {
            let im = self
                .lib
                .item(BITMAP, name)
                .and_then(|d| bitmap::decode(d).ok())
                .map(Rc::new);
            if im.is_none() {
                self.notes.insert(format!("no bitmap {name}"));
            }
            self.bitmaps.insert(name.to_string(), im);
        }
        self.bitmaps[name].clone()
    }

    pub fn target_size(&self, name: &str) -> Option<(usize, usize, i32, i32, i32)> {
        let t = self.targets.get(name)?;
        let n = |k: &str| prop(&t.props, k).and_then(|v| v.parse::<f32>().ok());
        Some((
            n("Width")? as usize,
            n("Height")? as usize,
            n("X").unwrap_or(0.0) as i32,
            n("Y").unwrap_or(0.0) as i32,
            n("Layer").unwrap_or(0.0) as i32,
        ))
    }

    /// a new frame: every render target is drawn again when next asked for
    pub fn begin(&mut self) {
        self.done.clear();
        self.keys.clear();
        self.key_busy.clear();
        self.scene_keys.clear();
        self.drawn = 0;
    }

    /// a scene as a number, and the render targets its nodes draw
    fn scene_key(&mut self, name: &str) -> (u64, Vec<String>) {
        if let Some(k) = self.scene_keys.get(name) {
            return k.clone();
        }
        use std::hash::{Hash, Hasher};
        fn walk(
            n: &Node,
            h: &mut std::collections::hash_map::DefaultHasher,
            uses: &mut Vec<String>,
        ) {
            (
                n.kind,
                &n.name,
                n.x.to_bits(),
                n.y.to_bits(),
                n.rot.to_bits(),
                n.sx.to_bits(),
                n.sy.to_bits(),
                n.px.to_bits(),
                n.py.to_bits(),
                n.enabled,
                n.order,
            )
                .hash(h);
            n.props.hash(h);
            for e in &n.effects {
                e.class.hash(h);
                e.props.hash(h);
                if let Some(("RenderTarget", t)) =
                    prop(&e.props, "Image").and_then(|i| i.trim_start_matches('/').split_once(':'))
                {
                    uses.push(t.to_string());
                }
            }
            for c in &n.children {
                walk(c, h, uses);
            }
        }
        let (mut h, mut uses) = (std::collections::hash_map::DefaultHasher::new(), vec![]);
        if let Some(sc) = self.scenes.get(name) {
            walk(&sc.root, &mut h, &mut uses);
        }
        let k = (h.finish(), uses);
        self.scene_keys.insert(name.to_string(), k.clone());
        k
    }

    /// what a render target is drawn from, as a number
    #[allow(clippy::only_used_in_recursion)] // only handed on; a ring of targets ends at key_busy below
    fn key_of(&mut self, name: &str, depth: u32) -> u64 {
        use std::hash::{Hash, Hasher};
        if let Some(k) = self.keys.get(name) {
            return *k;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        name.hash(&mut h);
        // a target that draws itself (the app menu's lists): inside its own key it counts by its name alone, and
        // that short key is never kept
        if !self.key_busy.insert(name.to_string()) {
            return h.finish();
        }
        {
            for path in self
                .targets
                .get(name)
                .map(|t| t.cameras.clone())
                .unwrap_or_default()
            {
                let Some((scene_name, _)) = scene::split_path(&path) else {
                    continue;
                };
                if self
                    .shown
                    .as_ref()
                    .is_some_and(|s| !s.contains(scene::last(&scene_name)))
                {
                    continue;
                }
                let (k, uses) = self.scene_key(&scene_name);
                (path, k).hash(&mut h);
                for u in uses {
                    self.key_of(&u, depth + 1).hash(&mut h);
                }
            }
        }
        let k = h.finish();
        self.key_busy.remove(name);
        self.keys.insert(name.to_string(), k);
        k
    }

    pub fn target(&mut self, name: &str, depth: u32) -> Option<Rc<Image>> {
        if let Some(g) = self.given.get(name) {
            return Some(g.clone());
        }
        if let Some(d) = self.done.get(name) {
            return Some(d.clone());
        }
        if depth > 12 {
            self.notes
                .insert(format!("render target {name} draws itself"));
            return None;
        }
        let key = self.key_of(name, depth);
        if let Some((k, im)) = self.kept.get(name) {
            if *k == key {
                let im = im.clone();
                self.done.insert(name.to_string(), im.clone());
                return Some(im);
            }
        }
        self.drawn += 1;
        let (w, h, ..) = self.target_size(name)?;
        let mut im = Image::new(w.clamp(1, 4096), h.clamp(1, 4096));
        // read (the engine keeps one list of cameras in ascending SequenceNumber): equal numbers stay as stored
        let mut cams = self.targets[name].cameras.clone();
        cams.sort_by_key(|p| self.camera_seq(p).unwrap_or(0));
        for path in cams {
            self.camera(&mut im, &path, depth);
        }
        let im = Rc::new(im);
        self.done.insert(name.to_string(), im.clone());
        self.kept.insert(name.to_string(), (key, im.clone()));
        Some(im)
    }

    fn camera_seq(&self, path: &str) -> Option<i32> {
        let (scene_name, steps) = scene::split_path(path)?;
        let mut node = &self.scenes.get(&scene_name)?.root;
        for s in &steps {
            node = node.children.iter().find(|c| c.name == *s)?;
        }
        Some(node.seq)
    }

    /// what one camera sees, into its viewport of `dst`
    fn camera(&mut self, dst: &mut Image, path: &str, depth: u32) {
        let Some((scene_name, steps)) = scene::split_path(path) else {
            return;
        };
        let Some(sc) = self.scenes.get(&scene_name).cloned() else {
            self.notes.insert(format!("no scene {scene_name}"));
            return;
        };
        // the camera's place: through its parents
        let (mut m, mut node, mut on) = (Mat::ONE, &sc.root, true);
        for s in &steps {
            let Some(c) = node.children.iter().find(|c| c.name == *s) else {
                self.notes.insert(format!("no camera at {path}"));
                return;
            };
            m = m.then(local(c));
            on &= c.enabled;
            node = c;
        }
        if node.kind != CAMERA || !on {
            return;
        }
        // a scene is a view: the state machine shows or hides it as a whole
        if self
            .shown
            .as_ref()
            .is_some_and(|s| !s.contains(scene::last(&scene_name)))
        {
            return;
        }
        let (cx, cy) = m.at(0.0, 0.0);
        let vp = node.viewport;
        let (vw, vh) = (
            if vp[2] < 0.0 { dst.w as f32 } else { vp[2] },
            if vp[3] < 0.0 { dst.h as f32 } else { vp[3] },
        );
        let clip = Clip {
            x0: vp[0] as i32,
            y0: vp[1] as i32,
            x1: (vp[0] + vw) as i32,
            y1: (vp[1] + vh) as i32,
        };
        let view = Mat::shift(vp[0] - cx, vp[1] - cy);
        if node.clear {
            // read: the viewport is cleared to the camera's clear colour, which is 0,0,0,0 for all of them
            for y in clip.y0.max(0)..clip.y1.min(dst.h as i32) {
                for x in clip.x0.max(0)..clip.x1.min(dst.w as i32) {
                    dst.px[y as usize * dst.w + x as usize] = [0.0; 4];
                }
            }
        }
        // the scene's render nodes, the furthest first (inferred: the higher order number is further back)
        let mut list: Vec<(u32, usize, Mat, f32, &Node, String)> = vec![];
        fn gather<'a>(
            n: &'a Node,
            m: Mat,
            alpha: f32,
            path: String,
            list: &mut Vec<(u32, usize, Mat, f32, &'a Node, String)>,
        ) {
            if !n.enabled {
                return;
            }
            let m = m.then(local(n));
            let alpha = alpha
                * prop(&n.props, "AlphaValue")
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0);
            let path = format!("{path}/{}", n.name);
            if n.kind == RENDER {
                list.push((n.order, list.len(), m, alpha, n, path.clone()));
            }
            for c in &n.children {
                gather(c, m, alpha, path.clone(), list);
            }
        }
        for c in &sc.root.children {
            gather(c, view, 1.0, String::new(), &mut list);
        }
        list.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, _, m, alpha, n, npath) in list {
            // for looking into a picture: IHU_DIM_HIDE=name,name leaves render nodes out
            if std::env::var("IHU_DIM_HIDE")
                .is_ok_and(|h| h.split(',').any(|x| npath.ends_with(&format!("/{x}"))))
            {
                continue;
            }
            for e in &n.effects {
                // read (BitmapBrushColorMaskBlend): the mask bitmap stands unturned with its corner where the mask
                // node is; the picture's alpha is cut by the mask's; outside the mask's rectangle the mask counts as
                // OutsideMaskAlphaValue (that last part inferred)
                let mut mask = None;
                if let Some(mb) = prop(&e.props, "Mask").map(|v| {
                    v.trim_start_matches('/')
                        .trim_start_matches("Bitmap:")
                        .to_string()
                }) {
                    let at = match prop(&e.props, "MaskNode").and_then(scene::split_path) {
                        Some((_, steps)) => {
                            let (mut mm, mut nd) = (view, Some(&sc.root));
                            for st in &steps {
                                nd = nd.and_then(|n| n.children.iter().find(|c| c.name == *st));
                                if let Some(n) = nd {
                                    mm = mm.then(local(n));
                                }
                            }
                            nd.map(|_| mm.at(0.0, 0.0))
                        }
                        None => Some(m.at(0.0, 0.0)),
                    };
                    if let (Some((ax, ay)), Some(mi)) = (at, self.bitmap(&mb)) {
                        let outside = prop(&e.props, "OutsideMaskAlphaValue")
                            .and_then(|v| v.parse::<f32>().ok())
                            .unwrap_or(0.0);
                        let mut cover = vec![outside; dst.w * dst.h];
                        let (ax, ay) = (ax.round() as i32, ay.round() as i32);
                        for y in 0..mi.h as i32 {
                            for x in 0..mi.w as i32 {
                                let (dx, dy) = (ax + x, ay + y);
                                if dx >= 0
                                    && dy >= 0
                                    && (dx as usize) < dst.w
                                    && (dy as usize) < dst.h
                                {
                                    cover[dy as usize * dst.w + dx as usize] =
                                        mi.px[y as usize * mi.w + x as usize][3];
                                }
                            }
                        }
                        mask = Some(cover);
                    }
                }
                if e.class.starts_with("SolidColor") {
                    let (c, s) = (
                        nums(prop(&e.props, "FillColor").unwrap_or("")),
                        nums(prop(&e.props, "Size").unwrap_or("")),
                    );
                    if c.len() == 4 && s.len() == 2 && c[3] > 0.0 {
                        let mut fill = Image::new(
                            (s[0].round() as usize).clamp(1, 4096),
                            (s[1].round() as usize).clamp(1, 4096),
                        );
                        for p in fill.px.iter_mut() {
                            *p = [c[0], c[1], c[2], c[3]];
                        }
                        blit(
                            dst,
                            &fill,
                            m,
                            [1.0, 1.0, 1.0, alpha],
                            Blend::of(&e.props),
                            clip,
                            mask.as_deref(),
                        );
                    }
                    continue;
                }
                if e.class.starts_with("Text") {
                    let (Some(text), Some(style)) =
                        (prop(&e.props, "Text"), prop(&e.props, "Style"))
                    else {
                        continue;
                    };
                    if !self.fonts.there() {
                        self.notes
                            .insert("no font library: texts are not drawn".into());
                        continue;
                    }
                    let style = style
                        .trim_start_matches('/')
                        .trim_start_matches("TextStyle:");
                    let size = nums(prop(&e.props, "MaximumSize").unwrap_or(""));
                    let n = |k: &str| {
                        prop(&e.props, k)
                            .and_then(|v| v.parse::<u8>().ok())
                            .unwrap_or(0)
                    };
                    let place = crate::text::Place {
                        w: size.first().copied().unwrap_or(0.0),
                        h: size.get(1).copied().unwrap_or(0.0),
                        across: n("HorizontalAlignment"),
                        down: n("VerticalAlignment"),
                    };
                    let mut color = [1.0, 1.0, 1.0, alpha];
                    if let Some(c) = prop(&e.props, "TextColor")
                        .map(nums)
                        .filter(|c| c.len() == 4)
                    {
                        color = [c[0], c[1], c[2], c[3] * alpha];
                    }
                    match self.fonts.draw(&self.lib, style, text, color, place) {
                        Ok(Some((im, padx, pady))) => {
                            blit(
                                dst,
                                &im,
                                m.then(Mat::shift(-padx, -pady)),
                                [1.0; 4],
                                Blend::of(&e.props),
                                clip,
                                mask.as_deref(),
                            );
                        }
                        Ok(None) => {}
                        Err(why) => {
                            self.notes.insert(why);
                        }
                    }
                    continue;
                }
                let Some(im) = self.picture(e, depth) else {
                    continue;
                };
                let blend = Blend::of(&e.props);
                // read: the brush without a colour (the render targets' pictures) does not take the nodes' AlphaValue
                let alpha = if e.class == "BitmapBrushBlend" {
                    1.0
                } else {
                    alpha
                };
                let mut tint = [1.0, 1.0, 1.0, alpha];
                if let Some(c) = prop(&e.props, "Color").map(nums).filter(|c| c.len() == 4) {
                    tint = [c[0], c[1], c[2], c[3] * alpha];
                }
                if blend.0[0] == 1 {
                    // colour that carries its alpha already: a fainter picture needs fainter colour too
                    let a = tint[3];
                    for t in tint.iter_mut().take(3) {
                        *t *= a;
                    }
                }
                blit(dst, &im, m, tint, blend, clip, mask.as_deref());
            }
        }
    }

    pub fn picture(&mut self, e: &scene::Effect, depth: u32) -> Option<Rc<Image>> {
        let image = prop(&e.props, "Image")?.trim_start_matches('/');
        match image.split_once(':')? {
            ("Bitmap", name) => self.bitmap(name),
            ("RenderTarget", name) => self.target(name, depth + 1),
            // a picture the head unit sent (a file of the emulator's run folder)
            // ("<path>|<the file's time>": another file under an old name is another picture)
            ("File", path) => {
                let key = format!("File:{path}");
                if !self.bitmaps.contains_key(&key) {
                    let file = path.rsplit_once('|').map_or(path, |p| p.0);
                    let im = bitmap::read_png(std::path::Path::new(file))
                        .ok()
                        .map(Rc::new);
                    self.bitmaps.insert(key.clone(), im);
                }
                self.bitmaps[&key].clone()
            }
            _ => None,
        }
    }

    /// The 12-inch display: its windows over each other. Read: `Layer` is the chip's layer number and the lower number
    /// is in front; the windows hold colour that carries its alpha. While the map shows, the video layer lies behind
    /// all of them (inferred from a constant of the navigation view).
    /// `only`: the windows to draw, by the last part of their names; None: all of the display's.
    pub fn screen(&mut self, display: &str, w: usize, h: usize, only: Option<&[&str]>) -> Image {
        let mut wins: Vec<(i32, String, i32, i32)> = self
            .targets
            .iter()
            .filter(|(_, t)| t.class.contains("WindowSurface") && t.props.iter().all(|_| true))
            .filter_map(|(n, _)| {
                self.target_size(n)
                    .map(|(_, _, x, y, layer)| (layer, n.clone(), x, y))
            })
            .collect();
        wins.retain(|w| self.lib.item(TARGET, &w.1).is_some() && self.display_of(&w.1) == display);
        wins.retain(|w| only.is_none_or(|o| o.contains(&scene::last(&w.1))));
        wins.sort();
        wins.reverse();
        let mut out = Image::new(w, h);
        for p in out.px.iter_mut() {
            *p = [0.0, 0.0, 0.0, 1.0];
        }
        if let Some(v) = self.video.clone() {
            // read: Scene2D_VideoArea is one video widget of 640x480 at 400,28, unscaled
            blit(
                &mut out,
                &v,
                Mat::shift(400.0, 28.0),
                [1.0; 4],
                Blend::OVER,
                Clip {
                    x0: 400,
                    y0: 28,
                    x1: 1040,
                    y1: 508,
                },
                None,
            );
        }
        for (_, name, x, y) in wins {
            if let Some(im) = self.target(&name, 0) {
                blit(
                    &mut out,
                    &im,
                    Mat::shift(x as f32, y as f32),
                    [1.0; 4],
                    Blend::OVER,
                    Clip {
                        x0: 0,
                        y0: 0,
                        x1: w as i32,
                        y1: h as i32,
                    },
                    None,
                );
            }
        }
        out
    }

    fn display_of(&self, target: &str) -> String {
        let Some(d) = self.lib.item(TARGET, target) else {
            return String::new();
        };
        let u = |o: usize| {
            d.get(o..o + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        };
        scene::last(&self.lib.name(u(0x14))).to_string()
    }
}
