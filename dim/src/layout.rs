//! Candera's layout, as read from the display's program (one reading; the same steps give back the stored positions of the library's groups). It runs only on the group of
//! a LayoutWidget2D: a measure pass (what each node wants) and an arrange pass (where it goes). A group has a
//! stack, an overlay or a grid layouter, every other node the default one, and a text a widget writes into is
//! laid out by that widget. Not done: turn and scale, right-to-left, a node's least and most size (none stored).
use crate::render::Stage;
use crate::scene::{self, prop, Node};
use std::collections::HashMap;

const BIG: f32 = 3.0e38;

struct L {
    x: f32,
    y: f32,
    px: f32,
    py: f32,
    /// a render node's own rectangle; a stated one stands for all below
    rect: Option<[f32; 4]>,
    stated: bool,
    margin: [f32; 4],
    size: [f32; 2],
    align: [u8; 2],
    cell: (usize, usize),
    lay: u32,
    orient: u32,
    rows: Vec<f32>,
    cols: Vec<f32>,
    /// a text under a widget: what the widget reports as its size, how its brush aligns it, and whether the
    /// widget makes the brush's box the text's own size (truncation method 4, the default)
    text: Option<([f32; 2], u8, bool)>,
    pref: [f32; 2],
    kids: Vec<L>,
}

fn floats(v: Option<&str>) -> Vec<f32> {
    v.map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect())
        .unwrap_or_default()
}

fn build(
    stage: &mut Stage,
    n: &Node,
    path: &mut Vec<String>,
    widgets: &HashMap<Vec<String>, Vec<(String, String)>>,
) -> L {
    let num = |k: &str, d: u8| {
        prop(&n.props, k)
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(d)
    };
    let m = floats(prop(&n.props, "Margin"));
    let s = floats(prop(&n.props, "Size"));
    let mut l = L {
        x: n.x,
        y: n.y,
        px: n.px,
        py: n.py,
        rect: None,
        stated: n.brect.is_some(),
        margin: if m.len() == 4 {
            [m[0], m[1], m[2], m[3]]
        } else {
            [0.0; 4]
        },
        size: if s.len() == 2 {
            [s[0], s[1]]
        } else {
            [-1.0, -1.0]
        },
        // 0 start, 1 middle, 2 end, 3 stretch; the middle where nothing is said
        align: [num("HorizontalAlignment", 1), num("VerticalAlignment", 1)],
        cell: (usize::from(num("Row", 0)), usize::from(num("Column", 0))),
        lay: n.lay,
        orient: n.orient,
        rows: n.rows.clone(),
        cols: n.cols.clone(),
        text: None,
        pref: [0.0; 2],
        kids: vec![],
    };
    if n.kind == 0x987 {
        if let Some(e) = n.effects.first() {
            if e.class.contains("Text") {
                let max = floats(prop(&e.props, "MaximumSize"));
                let max = if max.len() == 2 {
                    [max[0].max(0.0), max[1].max(0.0)]
                } else {
                    [0.0, 0.0]
                };
                l.rect = Some([0.0, 0.0, max[0], max[1]]);
                if let Some(w) = widgets.get(path) {
                    let own = prop(w, "TruncationMethod").unwrap_or("4") == "4";
                    let inherit = prop(w, "InheritBrushProperties") == Some("1");
                    let size = if own {
                        let style = prop(&e.props, "Style")
                            .unwrap_or("")
                            .trim_start_matches('/')
                            .trim_start_matches("TextStyle:")
                            .to_string();
                        let (tw, th) = stage.fonts.measure(
                            &stage.lib,
                            &style,
                            prop(&e.props, "Text").unwrap_or(""),
                        );
                        [tw, th]
                    } else if inherit {
                        max
                    } else {
                        let f = |k: &str| prop(w, k).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                        [f("Width"), f("Height")]
                    };
                    let h = if inherit {
                        prop(&e.props, "HorizontalAlignment")
                    } else {
                        prop(w, "HorizontalAlignment")
                    }
                    .and_then(|v| v.parse::<u8>().ok())
                    .unwrap_or(0);
                    l.text = Some((size, if h > 2 { 0 } else { h }, own));
                }
            } else if prop(&e.props, "Image").is_some() {
                let (w, h) = stage
                    .picture(e, 0)
                    .map_or((0.0, 0.0), |im| (im.w as f32, im.h as f32));
                l.rect = Some([0.0, 0.0, w, h]);
            } else {
                l.rect = Some([0.0; 4]);
            }
        }
    }
    if let Some(b) = n.brect {
        l.rect = Some(b);
    }
    for c in n
        .children
        .iter()
        .filter(|c| prop(&c.props, "Pooled").is_none())
    {
        path.push(c.name.clone());
        l.kids.push(build(stage, c, path, widgets));
        path.pop();
    }
    l
}

/// the pictures' box below a node, in the node's own space; nodes that are off count too
fn bbox(n: &L, ox: f32, oy: f32) -> Option<[f32; 4]> {
    let add = |a: Option<[f32; 4]>, b: [f32; 4]| {
        Some(a.map_or(b, |a| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        }))
    };
    let mut r = n.rect.and_then(|q| {
        add(
            None,
            [ox + q[0], oy + q[1], ox + q[0] + q[2], oy + q[1] + q[3]],
        )
    });
    if n.stated {
        return r;
    }
    for k in &n.kids {
        if let Some(b) = bbox(k, ox + k.x + k.px, oy + k.y + k.py) {
            r = add(r, b);
        }
    }
    r
}

fn client(n: &L) -> [f32; 2] {
    [
        n.pref[0] + n.margin[0] + n.margin[2],
        n.pref[1] + n.margin[1] + n.margin[3],
    ]
}

fn measure(n: &mut L, avail: [f32; 2]) {
    let inner = [
        if n.size[0] >= 0.0 {
            n.size[0]
        } else {
            avail[0] - (n.margin[0] + n.margin[2])
        },
        if n.size[1] >= 0.0 {
            n.size[1]
        } else {
            avail[1] - (n.margin[1] + n.margin[3])
        },
    ];
    let d = on_measure(n, inner);
    n.pref = [
        if n.size[0] >= 0.0 {
            n.size[0]
        } else {
            d[0].max(0.0)
        },
        if n.size[1] >= 0.0 {
            n.size[1]
        } else {
            d[1].max(0.0)
        },
    ];
}

fn on_measure(n: &mut L, avail: [f32; 2]) -> [f32; 2] {
    if let Some((size, ..)) = n.text {
        return [size[0].min(avail[0]), size[1].min(avail[1])];
    }
    match n.lay {
        4 => {
            let (mut a, mut total, mut most) = (avail, 0.0f32, 0.0f32);
            let o = n.orient as usize & 1;
            for k in &mut n.kids {
                measure(k, a);
                let c = client(k);
                total += c[o];
                most = most.max(c[1 - o]);
                a[o] -= c[o];
            }
            if o == 0 {
                [total, most]
            } else {
                [most, total]
            }
        }
        3 => {
            let mut m = [0.0f32; 2];
            for k in &mut n.kids {
                measure(k, avail);
                let c = client(k);
                m = [m[0].max(c[0]), m[1].max(c[1])];
            }
            m
        }
        2 => {
            let (rows, cols) = (n.rows.clone(), n.cols.clone());
            for k in &mut n.kids {
                if k.cell.0 < rows.len() && k.cell.1 < cols.len() {
                    measure(k, [cols[k.cell.1], rows[k.cell.0]]);
                }
            }
            [cols.iter().sum(), rows.iter().sum()]
        }
        _ => bbox(n, 0.0, 0.0).map_or([0.0, 0.0], |b| [b[2] - b[0], b[3] - b[1]]),
    }
}

/// area and r: x, y, w, h
fn align(area: [f32; 4], r: &mut [f32; 4], how: [u8; 2]) {
    for (i, a) in how.iter().enumerate() {
        match a {
            0 => r[i] = area[i],
            1 => r[i] = area[i] + (area[i + 2] - r[i + 2]) * 0.5,
            2 => r[i] = area[i] + area[i + 2] - r[i + 2],
            3 => {
                r[i] = area[i];
                r[i + 2] = area[i + 2];
            }
            _ => {}
        }
    }
}

fn arrange(n: &mut L, rect: [f32; 4], root: bool) {
    let mut r = [n.x, n.y, n.pref[0], n.pref[1]];
    if !root {
        let m = n.margin;
        (r[0], r[1]) = (0.0, 0.0);
        let w = if rect[2] < BIG {
            rect[2] - (m[0] + m[2])
        } else {
            n.pref[0]
        };
        let h = if rect[3] < BIG {
            rect[3] - (m[1] + m[3])
        } else {
            n.pref[1]
        };
        align(
            [rect[0] + m[0], rect[1] + m[1], w.max(0.0), h.max(0.0)],
            &mut r,
            n.align,
        );
    }
    on_arrange(n, r);
}

fn on_arrange(n: &mut L, rect: [f32; 4]) {
    if let Some((size, h, _)) = n.text {
        (n.x, n.y) = (rect[0] + f32::from(h) * (rect[2] - size[0]) * 0.5, rect[1]);
        return;
    }
    match n.lay {
        4 => {
            let own = client(n);
            let (mut remw, mut remh) = (
                if rect[2] < BIG { rect[2] } else { own[0] },
                if rect[3] < BIG { rect[3] } else { own[1] },
            );
            let (mut x, mut y) = (0.0f32, 0.0f32);
            let across = n.orient == 0;
            for k in &mut n.kids {
                let c = client(k);
                let w = (if across { c[0] } else { rect[2] }).min(remw);
                let h = (if across { rect[3] } else { c[1] }).min(remh);
                let mut r = [x, y, k.pref[0], k.pref[1]];
                align([x, y, w, h], &mut r, k.align);
                arrange(k, r, false);
                if across {
                    x += w;
                    remw -= w;
                } else {
                    y += h;
                    remh -= h;
                }
            }
            (n.x, n.y) = (rect[0], rect[1]);
        }
        3 => {
            for k in &mut n.kids {
                arrange(k, [0.0, 0.0, rect[2], rect[3]], false);
            }
            (n.x, n.y) = (rect[0], rect[1]);
        }
        2 => {
            let (rows, cols) = (n.rows.clone(), n.cols.clone());
            for k in &mut n.kids {
                let (r, c) = k.cell;
                if r < rows.len() && c < cols.len() {
                    arrange(
                        k,
                        [
                            cols[..c].iter().sum(),
                            rows[..r].iter().sum(),
                            cols[c],
                            rows[r],
                        ],
                        false,
                    );
                }
            }
            (n.x, n.y) = (rect[0], rect[1]);
        }
        _ => {
            // the node is moved so that its pictures' box lands in the rectangle
            let b = bbox(n, 0.0, 0.0);
            let (bw, bh) = b.map_or((0.0, 0.0), |b| (b[2] - b[0], b[3] - b[1]));
            let (bx, by) = b.map_or((n.x, n.y), |b| (n.x + n.px + b[0], n.y + n.py + b[1]));
            let mut r = [0.0, 0.0, bw, bh];
            align(rect, &mut r, n.align);
            (n.x, n.y) = (r[0] + (n.x - bx), r[1] + (n.y - by));
        }
    }
}

fn back(l: &L, n: &mut Node, root: bool) {
    if !root {
        (n.x, n.y) = (l.x, l.y);
    }
    if let (Some((size, _, true)), Some(e)) = (l.text, n.effects.first_mut()) {
        // the widget makes the brush's box the text's own size: the text then starts at the node
        e.props.retain(|p| p.0 != "MaximumSize");
        e.props.push((
            "MaximumSize".into(),
            format!("{},{}", size[0].max(0.0), size[1].max(0.0)),
        ));
    }
    for (lk, nk) in l.kids.iter().zip(
        n.children
            .iter_mut()
            .filter(|c| prop(&c.props, "Pooled").is_none()),
    ) {
        back(lk, nk, false);
    }
}

/// Every LayoutWidget2D's group, laid out with the texts as they are now. (The program does it when it has marked
/// the widget; with empty texts the result is what the library stores, so doing it always changes nothing else.)
pub fn run(stage: &mut Stage) {
    let names: Vec<String> = stage.scenes.keys().cloned().collect();
    for name in names {
        let widgets = stage.scenes[&name].widgets.clone();
        // the texts that a widget writes into, by the node's path in its scene
        type Place = (String, Vec<String>); // a scene and a node's path in it
        let mut texts: HashMap<Place, Vec<(String, String)>> = HashMap::new();
        for w in widgets.iter().filter(|w| w.class == "TextEffectWidget2D") {
            if let Some(at) = prop(&w.props, "Node").and_then(scene::split_path) {
                texts.insert(at, w.props.clone());
            }
        }
        for w in widgets.iter().filter(|w| w.class == "LayoutWidget2D") {
            let Some((sc, steps)) = prop(&w.props, "LayoutGroupNode").and_then(scene::split_path)
            else {
                continue;
            };
            // one group of the library does not come out as stored by these rules (the ledger: unexplained)
            if steps
                .last()
                .is_some_and(|s| s == "Group_ExtendedRangeLayout")
            {
                continue;
            }
            let Some(group) = stage
                .scenes
                .get_mut(&sc)
                .and_then(|s| s.root.find(&steps))
                .map(|n| n.clone())
            else {
                continue;
            };
            let here: HashMap<Vec<String>, Vec<(String, String)>> = texts
                .iter()
                .filter(|(k, _)| k.0 == sc)
                .map(|(k, v)| (k.1.clone(), v.clone()))
                .collect();
            let mut path = steps.clone();
            let mut l = build(stage, &group, &mut path, &here);
            let avail = [
                if l.size[0] >= 0.0 { l.size[0] } else { BIG },
                if l.size[1] >= 0.0 { l.size[1] } else { BIG },
            ];
            measure(&mut l, avail);
            let at = [l.x, l.y, avail[0], avail[1]];
            arrange(&mut l, at, true);
            if let Some(n) = stage.scenes.get_mut(&sc).and_then(|s| s.root.find(&steps)) {
                back(&l, n, true);
            }
        }
    }
}
