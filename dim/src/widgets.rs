//! The widgets of the scenes, as the display's engine runs them (rules read from its program: the ledger
//! read from the display's program). The library says which node each widget works on; the program gives it
//! values; here they come from `Values`, by "<scene>/<widget>" for the main one and "<scene>/<widget>.<Property>".
//! A property that is not stated is 0. Not done: fades and timed movement (values take effect at once), colour,
//! layout, bar graph and list widgets.
use crate::render::Stage;
use crate::scene::{self, last, prop};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug)]
pub enum Set {
    Y(f32),
    Alpha(f32),
    Enabled(bool),
    /// taken out of its layout group (the program moves such a node to the widget's pool group)
    Pooled(bool),
    At(f32, f32),
}

#[derive(Default)]
pub struct Values {
    pub numbers: HashMap<String, f32>,
    pub texts: HashMap<String, String>,
    /// nodes the program moves itself, without a widget: (scene, node name, what)
    pub nodes: Vec<(String, String, Set)>,
}

impl Values {
    pub fn set(&mut self, scene: &str, widget: &str, v: f32) {
        self.numbers.insert(format!("{scene}/{widget}"), v);
    }
    pub fn on(&mut self, scene: &str, widget: &str, on: bool) {
        self.set(scene, widget, if on { 1.0 } else { 0.0 });
    }
    pub fn at(&mut self, scene: &str, widget: &str, x: f32, y: f32) {
        self.numbers
            .insert(format!("{scene}/{widget}.Position.x"), x);
        self.numbers
            .insert(format!("{scene}/{widget}.Position.y"), y);
    }
    pub fn scale(&mut self, scene: &str, widget: &str, x: f32, y: f32) {
        self.numbers.insert(format!("{scene}/{widget}.Scale.x"), x);
        self.numbers.insert(format!("{scene}/{widget}.Scale.y"), y);
    }
    pub fn color(&mut self, scene: &str, widget: &str, c: [f32; 4]) {
        self.texts.insert(
            format!("{scene}/{widget}.TextColor"),
            format!("{},{},{},{}", c[0], c[1], c[2], c[3]),
        );
    }
    pub fn text(&mut self, scene: &str, widget: &str, t: &str) {
        self.texts
            .insert(format!("{scene}/{widget}"), t.to_string());
    }
}

pub fn apply(stage: &mut Stage, values: &Values) {
    let mut used: BTreeSet<String> = BTreeSet::new();
    let names: Vec<String> = stage.scenes.keys().cloned().collect();
    for name in names {
        let short = last(&name).to_string();
        for w in stage.scenes[&name].widgets.clone() {
            let key = format!("{short}/{}", w.name);
            let mut num = |p: &str| {
                let k = if p.is_empty() {
                    key.clone()
                } else {
                    format!("{key}.{p}")
                };
                let v = values.numbers.get(&k).copied();
                if v.is_some() {
                    used.insert(k);
                }
                v
            };
            let stored = |p: &str| {
                prop(&w.props, p)
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.0)
            };
            // a widget's node is named with its scene, which need not be the widget's own
            let node = |key: &str| prop(&w.props, key).and_then(scene::split_path);
            macro_rules! find {
                ($at:expr) => {
                    stage
                        .scenes
                        .get_mut(&$at.0)
                        .and_then(|sc| sc.root.find(&$at.1))
                };
            }
            match w.class.as_str() {
                "ImageEffectWidget2D" => {
                    // a picture the program names (the dynamic tell-tales)
                    let (Some(steps), Some(image)) = (node("ImageNode"), values.texts.get(&key))
                    else {
                        continue;
                    };
                    used.insert(key.clone());
                    if let Some(e) = find!(steps).and_then(|n| n.effects.first_mut()) {
                        e.props.retain(|(k, _)| k != "Image");
                        if image.starts_with("File:") {
                            e.props.push(("Image".into(), image.clone()));
                        } else if !image.is_empty() {
                            e.props.push(("Image".into(), format!("Bitmap:{image}")));
                        }
                    }
                }
                "ReplaceableImageWidget2D" => {
                    // skin 0: the picture named. (Skins 1 to 4 take a picture of the same name from the skin's
                    // container: not done.)
                    let (Some(steps), Some(image)) =
                        (node("ImageNode"), prop(&w.props, "ImageFullName"))
                    else {
                        continue;
                    };
                    if let Some(e) = find!(steps).and_then(|n| n.effects.first_mut()) {
                        e.props.retain(|(k, _)| k != "Image");
                        e.props.push(("Image".into(), format!("Bitmap:{image}")));
                    }
                }
                "TelltaleWidget2D" => {
                    let Some(steps) = node("TelltaleNode") else {
                        continue;
                    };
                    let on = num("").unwrap_or(stored("TelltaleEnabled")) != 0.0;
                    if let Some(n) = find!(steps) {
                        n.enabled = on;
                    }
                }
                "SwitcherWidget2D" => {
                    // the index counts the children from 0 and overwrites their own state; outside: none shows
                    let Some(steps) = node("SwitchGroup") else {
                        continue;
                    };
                    let index = num("").unwrap_or(stored("Index")) as i32;
                    if let Some(n) = find!(steps) {
                        for (i, c) in n.children.iter_mut().enumerate() {
                            c.enabled = i as i32 == index;
                        }
                    }
                }
                "TextEffectWidget2D" => {
                    // The widget carries style, box and alignment; the program sets the text. The library's own
                    // text is the designer's sample ("1024", "Answer"): it is left out unless a text is given
                    // (that every controller sets its texts when it binds is INFERRED).
                    let Some(steps) = node("Node") else { continue };
                    let text = values.texts.get(&key);
                    if text.is_some() {
                        used.insert(key.clone());
                    }
                    let style = values
                        .texts
                        .get(&format!("{key}.Style"))
                        .cloned()
                        .or(prop(&w.props, "Style").map(str::to_string));
                    if let Some(e) = find!(steps)
                        .and_then(|n| n.effects.iter_mut().find(|e| e.class.starts_with("Text")))
                    {
                        // (kept across frames: the first look decides)
                        if !e.props.iter().any(|(k, _)| k == "OwnBox") {
                            let own = e.props.iter().any(|(k, _)| k == "MaximumSize");
                            e.props
                                .push(("OwnBox".into(), if own { "1" } else { "0" }.into()));
                        }
                        let boxed = prop(&e.props, "OwnBox") == Some("1");
                        let mut put = |k: &str, v: String| {
                            e.props.retain(|(key, _)| key != k);
                            e.props.push((k.to_string(), v));
                        };
                        if let Some(s) =
                            style.filter(|_| prop(&w.props, "InheritBrushProperties") != Some("1"))
                        {
                            put("Style", s);
                        }
                        // with InheritBrushProperties the node's own brush keeps its style, alignment and box;
                        // without it the widget's stand (the details of this are INFERRED in the ledger)
                        if prop(&w.props, "InheritBrushProperties") != Some("1") {
                            for k in ["HorizontalAlignment", "VerticalAlignment"] {
                                put(k, prop(&w.props, k).unwrap_or("0").to_string());
                            }
                            // The box: the brush's own MaximumSize where the library states one, else the widget's
                            // Width and Height. OURS, from three cases the pictures beside them settle: the speed
                            // figures stand over their unit only in the brush's 158, the temperature clears its
                            // unit only in the brush's 50, and the hours meet the minutes only in the widget's 60.
                            if !boxed {
                                if let (Some(wd), Some(h)) =
                                    (prop(&w.props, "Width"), prop(&w.props, "Height"))
                                {
                                    put("MaximumSize", format!("{wd},{h}"));
                                }
                            }
                        }
                        if let Some(b) = values.texts.get(&format!("{key}.Box")) {
                            put("MaximumSize", b.clone());
                        }
                        if let Some(c) = values.texts.get(&format!("{key}.TextColor")) {
                            put("TextColor", c.clone());
                        }
                        put("Text", text.cloned().unwrap_or_default());
                    }
                }
                "TubeWidget2D" | "CustomTubeWidget2D" => {
                    // strictly linear, and the node's turn is replaced by it; the value is held inside its range
                    let Some(steps) = node("IndicatorNode") else {
                        continue;
                    };
                    let (lo, hi) = (
                        num("MinimumValue").unwrap_or(stored("MinimumValue")),
                        num("MaximumValue").unwrap_or(stored("MaximumValue")),
                    );
                    let (a0, a1) = (stored("MinimumAngle"), stored("MaximumAngle"));
                    if hi == lo {
                        continue;
                    }
                    let v = num("")
                        .unwrap_or(stored("Value"))
                        .clamp(lo.min(hi), lo.max(hi));
                    let part = (a1 - a0) * (v - lo) / (hi - lo);
                    if let Some(n) = find!(steps) {
                        n.rot = if a1 < a0 { part } else { a0 + part };
                    }
                }
                "TransformationWidget2D" => {
                    // type 0 scale, 1 position, 2 turn; only a turn or a place given by the program is done
                    let Some(steps) = node("TransformationNode") else {
                        continue;
                    };
                    let (rot, x, y) = (num("Rotation"), num("Position.x"), num("Position.y"));
                    let scale = (num("Scale.x"), num("Scale.y"));
                    if let Some(n) = find!(steps) {
                        if let (Some(x), Some(y)) = scale {
                            (n.sx, n.sy) = (x, y);
                        }
                        if let Some(r) = rot {
                            n.rot = r;
                        }
                        if let (Some(x), Some(y)) = (x, y) {
                            (n.x, n.y) = (x, y);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    lists(stage, values, &mut used);
    fn named<'a>(n: &'a mut scene::Node, name: &str) -> Option<&'a mut scene::Node> {
        if n.name == name {
            return Some(n);
        }
        n.children.iter_mut().find_map(|c| named(c, name))
    }
    for (scene_name, node, set) in &values.nodes {
        let found = stage
            .scenes
            .iter_mut()
            .find(|(k, _)| last(k) == scene_name)
            .and_then(|(_, s)| named(&mut s.root, node));
        match (found, set) {
            (Some(n), Set::Y(y)) => n.y = *y,
            (Some(n), Set::Enabled(on)) => n.enabled = *on,
            (Some(n), Set::At(x, y)) => (n.x, n.y) = (*x, *y),
            (Some(n), Set::Pooled(out)) => {
                n.props.retain(|p| p.0 != "Pooled");
                if *out {
                    n.props.push(("Pooled".into(), "1".into()));
                }
            }
            (Some(n), Set::Alpha(a)) => {
                n.props.retain(|p| p.0 != "AlphaValue");
                n.props.push(("AlphaValue".into(), a.to_string()));
            }
            (None, _) => {
                stage
                    .notes
                    .insert(format!("no node {node} in {scene_name}"));
            }
        }
    }
    for k in values.numbers.keys().chain(values.texts.keys()) {
        if !used.contains(k)
            && !k.ends_with(".Style")
            && !k.ends_with(".TextColor")
            && !k.contains("ListWidget2D")
        {
            stage.notes.insert(format!("no widget for the value {k}"));
        }
    }
}

/// The list widgets (the app menu's tabs and rows). Values: "<key>.Count" elements show, the rest are off;
/// "<key>.Top" is the first row in view, "<key>.Focus" the chosen one. The elements are the composites below the
/// widget's group, in their order. Read from the program (hmi-templates.md, part 4): rows stand one element's
/// height apart and the cursor node lies on the chosen row; tabs are as wide as their text, the stated distance
/// apart, a marker (named by "<key>.Marker", a node) lies under the chosen tab as wide as it, and the strip (the
/// node "<key>.Strip") shifts the least that brings the chosen tab into "<key>.Window" pixels.
/// INFERRED: that Layouter 1 is the one across. Not done: the scroll's movement in time, fading at the ends.
fn lists(stage: &mut Stage, values: &Values, used: &mut BTreeSet<String>) {
    let names: Vec<String> = stage.scenes.keys().cloned().collect();
    for name in names {
        let short = last(&name).to_string();
        for w in stage.scenes[&name].widgets.clone() {
            if !w.class.ends_with("ListWidget2D") {
                continue;
            }
            let key = format!("{short}/{}", w.name);
            let Some(&count) = values.numbers.get(&format!("{key}.Count")) else {
                continue;
            };
            used.extend(
                [".Count", ".Top", ".Focus", ".Window"]
                    .iter()
                    .map(|p| format!("{key}{p}")),
            );
            let num = |p: &str| {
                values
                    .numbers
                    .get(&format!("{key}.{p}"))
                    .copied()
                    .unwrap_or(0.0)
            };
            let (count, top, focus) = (count as usize, num("Top"), num("Focus"));
            let stored = |p: &str| {
                prop(&w.props, p)
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(0.0)
            };
            let across = stored("Layouter") == 1.0;
            let dims: Vec<f32> = prop(&w.props, "DefaultElementDimensions")
                .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
                .unwrap_or_default();
            let (ew, eh) = (
                dims.first().copied().unwrap_or(0.0),
                dims.get(1).copied().unwrap_or(0.0),
            );
            let Some(at) = prop(&w.props, "ListGroupNode").and_then(scene::split_path) else {
                continue;
            };
            // the texts of the elements, to measure the tabs
            fn first_text(n: &scene::Node) -> Option<(String, String)> {
                let own = n
                    .effects
                    .iter()
                    .find(|e| e.class.starts_with("Text"))
                    .map(|e| {
                        (
                            prop(&e.props, "Style")
                                .unwrap_or("")
                                .trim_start_matches('/')
                                .trim_start_matches("TextStyle:")
                                .to_string(),
                            prop(&e.props, "Text").unwrap_or("").to_string(),
                        )
                    });
                own.or_else(|| n.children.iter().find_map(first_text))
            }
            let texts: Vec<Option<(String, String)>> = match stage
                .scenes
                .get_mut(&at.0)
                .and_then(|sc| sc.root.find(&at.1))
            {
                Some(g) => g
                    .children
                    .iter()
                    .filter(|c| c.kind == 0x985)
                    .map(first_text)
                    .collect(),
                None => continue,
            };
            let widths: Vec<f32> = texts
                .iter()
                .map(|t| {
                    t.as_ref().map_or(ew, |(style, text)| {
                        stage.fonts.measure(&stage.lib, style, text).0.max(0.0)
                    })
                })
                .collect();
            let gap = stored("HorizontalListElementsSpacingDistance");
            let (mut x, mut chosen) = (0.0f32, (0.0f32, 0.0f32));
            if let Some(g) = stage
                .scenes
                .get_mut(&at.0)
                .and_then(|sc| sc.root.find(&at.1))
            {
                for (i, c) in g
                    .children
                    .iter_mut()
                    .filter(|c| c.kind == 0x985)
                    .enumerate()
                {
                    c.enabled = i < count;
                    if across {
                        (c.x, c.y) = (x, 0.0);
                        if i == focus as usize {
                            chosen = (x, widths[i]);
                        }
                        if i < count {
                            x += widths[i] + gap;
                        }
                    } else {
                        (c.x, c.y) = (0.0, (i as f32 - top) * eh);
                    }
                }
            }
            if !across {
                if let Some(n) = prop(&w.props, "CursorNode")
                    .and_then(scene::split_path)
                    .and_then(|c| stage.scenes.get_mut(&c.0).and_then(|sc| sc.root.find(&c.1)))
                {
                    n.y = (focus - top) * eh;
                    n.enabled = count > 0;
                }
                continue;
            }
            let window = num("Window");
            let shift = if window > 0.0 && chosen.0 + chosen.1 > window {
                window - (chosen.0 + chosen.1)
            } else {
                0.0
            };
            let node = |k: &str| values.texts.get(&format!("{key}.{k}")).cloned();
            fn named<'a>(n: &'a mut scene::Node, name: &str) -> Option<&'a mut scene::Node> {
                if n.name == name {
                    return Some(n);
                }
                n.children.iter_mut().find_map(|c| named(c, name))
            }
            if let Some(m) = node("Marker") {
                used.insert(format!("{key}.Marker"));
                let e = stage
                    .scenes
                    .get_mut(&name)
                    .and_then(|sc| named(&mut sc.root, &m))
                    .and_then(|n| n.effects.first().cloned());
                let iw = e
                    .and_then(|e| stage.picture(&e, 0))
                    .map_or(1.0, |im| im.w.max(1) as f32);
                if let Some(n) = stage
                    .scenes
                    .get_mut(&name)
                    .and_then(|sc| named(&mut sc.root, &m))
                {
                    (n.x, n.sx) = (chosen.0, chosen.1 / iw);
                }
            }
            if let Some(st) = node("Strip") {
                used.insert(format!("{key}.Strip"));
                if let Some(n) = stage
                    .scenes
                    .get_mut(&name)
                    .and_then(|sc| named(&mut sc.root, &st))
                {
                    n.x = shift;
                }
            }
        }
    }
}
