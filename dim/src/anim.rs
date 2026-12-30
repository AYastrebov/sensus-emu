//! The library's animations: what they set at a time, and the sets the display's program applies at its start
//! (read from the display's program). The key frames lie in the scenes (scene.rs reads them).
use crate::render::Stage;
use crate::scene::{self, last, Channel};
use crate::widgets::Values;

/// the values of a channel at t ms
pub fn at(c: &Channel, t: f32) -> Option<Vec<f32>> {
    let (first, end) = (c.keys.first()?, c.keys.last()?);
    if t <= first.0 {
        return Some(first.1.clone());
    }
    if t >= end.0 {
        return Some(end.1.clone());
    }
    // key i with time(i) < t <= time(i+1)
    let i = c.keys.windows(2).position(|w| w[0].0 < t && t <= w[1].0)?;
    let (a, b) = (&c.keys[i], &c.keys[i + 1]);
    let p = (t - a.0) / (b.0 - a.0);
    let mix = |f: f32| {
        a.1.iter()
            .zip(&b.1)
            .map(|(x, y)| x + (y - x) * f)
            .collect::<Vec<f32>>()
    };
    Some(match c.interp {
        0 => a.1.clone(),
        4 => {
            // only "in and out" with the function Back occurs: f(x) = (a+1) x^3 - a x^2
            let amp = c.ease.map_or(0.0, |e| e.2);
            let f = |x: f32| (amp + 1.0) * x * x * x - amp * x * x;
            mix(match c.ease.map(|e| e.0) {
                Some(0) => f(p),
                Some(1) => 1.0 - f(1.0 - p),
                Some(_) if p < 0.5 => f(2.0 * p) / 2.0,
                Some(_) => 1.0 - f(2.0 * (1.0 - p)) / 2.0,
                None => p,
            })
        }
        3 => {
            let mut pts: Vec<(f32, &Vec<f32>)> = vec![(a.0, &a.1)];
            pts.extend(
                c.bezier
                    .iter()
                    .filter(|k| k.0 > a.0 && k.0 <= b.0)
                    .map(|k| (k.0, &k.1)),
            );
            pts.push((b.0, &b.1));
            if pts.len() == 2 {
                return Some(mix(p));
            }
            // de Casteljau over (time, values); the parameter where the curve's time is t, by halving
            let point = |s: f32| -> (f32, Vec<f32>) {
                let mut q: Vec<(f32, Vec<f32>)> =
                    pts.iter().map(|(t, v)| (*t, (*v).clone())).collect();
                while q.len() > 1 {
                    q = q
                        .windows(2)
                        .map(|w| {
                            (
                                w[0].0 + (w[1].0 - w[0].0) * s,
                                w[0].1
                                    .iter()
                                    .zip(&w[1].1)
                                    .map(|(x, y)| x + (y - x) * s)
                                    .collect(),
                            )
                        })
                        .collect();
                }
                q.remove(0)
            };
            let (mut lo, mut hi) = (0.0f32, 1.0f32);
            for _ in 0..24 {
                let mid = (lo + hi) / 2.0;
                if point(mid).0 < t {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            point((lo + hi) / 2.0).1
        }
        _ => mix(p),
    })
}

/// How long an animation runs, in ms (its item).
pub fn duration(stage: &Stage, name: &str) -> f32 {
    stage
        .lib
        .item(0x1100, name)
        .and_then(|d| d.get(0x18..0x1c))
        .map_or(0.0, |b| u32::from_le_bytes(b.try_into().unwrap()) as f32)
}

/// Every animation whose name has `part` in it, set to its state at `t` ms (None: its end). Nodes are changed in
/// the scenes; widget properties go into `values` (by "<scene>/<widget>" for Value, else ".<Property>").
pub fn apply(stage: &mut Stage, part: &str, skip: &str, t: Option<f32>, values: &mut Values) {
    let names: Vec<String> = stage.scenes.keys().cloned().collect();
    for scene_name in names {
        let anims: Vec<(String, Vec<Channel>)> = stage.scenes[&scene_name]
            .anims
            .iter()
            .filter(|a| a.0.contains(part) && (skip.is_empty() || !a.0.contains(skip)))
            .cloned()
            .collect();
        for (name, channels) in anims {
            let t = t.unwrap_or_else(|| {
                duration(stage, &name).max(
                    channels
                        .iter()
                        .filter_map(|c| c.keys.last().map(|k| k.0))
                        .fold(0.0, f32::max),
                )
            });
            for c in &channels {
                let Some(v) = at(c, t) else { continue };
                let Some((scene, path)) = scene::split_path(&c.path) else {
                    continue;
                };
                if c.prop_id == 100 {
                    let key = format!(
                        "{}/{}",
                        last(&scene),
                        path.last().map_or("", |s| s.as_str())
                    );
                    values.numbers.insert(
                        if c.prop == "Value" {
                            key
                        } else {
                            format!("{key}.{}", c.prop)
                        },
                        v[0],
                    );
                    continue;
                }
                if c.prop_id == 55 {
                    continue; // an effect's colour: not done
                }
                let Some(n) = stage
                    .scenes
                    .get_mut(&scene)
                    .and_then(|s| s.root.find(&path))
                else {
                    stage
                        .notes
                        .insert(format!("animation {}: no node {}", last(&name), c.path));
                    continue;
                };
                let comp = |id: u32| {
                    c.comps
                        .iter()
                        .position(|x| *x == id)
                        .and_then(|i| v.get(i).copied())
                };
                match c.prop_id {
                    50 => n.rot = v[0],
                    51 => {
                        n.sx = comp(2).unwrap_or(n.sx);
                        n.sy = comp(3).unwrap_or(n.sy);
                    }
                    52 => {
                        n.x = comp(2).unwrap_or(n.x);
                        n.y = comp(3).unwrap_or(n.y);
                    }
                    53 => n.enabled = v[0] > 0.5,
                    54 => {
                        n.props.retain(|p| p.0 != "AlphaValue");
                        n.props.push(("AlphaValue".into(), v[0].to_string()));
                    }
                    _ => {}
                }
            }
        }
    }
}

/// What the program does with the start-up animations for a display mode (GlobalViewController12): modes 0 and 2
/// the first frame of the IdleState set; 1, 5, 7, 8, 9 its end; 3, 4, 6 its end and then the end of the FullHMI
/// set. `crank`: the sweep of the needles at a start (modes 3 and 4), at this time in ms instead of FullHMI.
/// (The Polestar skin's variant is left out.)
pub fn startup(stage: &mut Stage, mode: u8, crank: Option<f32>, values: &mut Values) {
    match mode {
        0 | 2 => apply(stage, "IdleState", "_PS", Some(0.0), values),
        3 | 4 | 6 => {
            apply(stage, "IdleState", "_PS", None, values);
            match crank {
                Some(t) => apply(stage, "Crank", "", Some(t), values),
                None => apply(stage, "FullHMI", "", None, values),
            }
        }
        _ => apply(stage, "IdleState", "_PS", None, values),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ch(interp: u32, keys: &[(f32, f32)], bez: &[(f32, f32)]) -> Channel {
        let k = |l: &[(f32, f32)]| l.iter().map(|(t, v)| (*t, vec![*v])).collect();
        Channel {
            path: String::new(),
            prop_id: 54,
            prop: String::new(),
            comps: vec![1],
            interp,
            ease: (interp == 4).then_some((2, 0, 0.0)),
            keys: k(keys),
            bezier: k(bez),
        }
    }
    #[test]
    fn channels_by_the_engines_rules() {
        // a step holds the left key until after the right one's time, but the last key counts at its time
        let s = ch(0, &[(0.0, 0.0), (100.0, 1.0), (200.0, 0.0)], &[]);
        assert_eq!(
            (
                at(&s, 100.0).unwrap()[0],
                at(&s, 101.0).unwrap()[0],
                at(&s, 200.0).unwrap()[0]
            ),
            (0.0, 1.0, 0.0)
        );
        assert_eq!(
            at(&ch(1, &[(10.0, 2.0), (20.0, 4.0)], &[]), 15.0).unwrap()[0],
            3.0
        );
        assert_eq!(
            at(&ch(1, &[(10.0, 2.0), (20.0, 4.0)], &[]), 0.0).unwrap()[0],
            2.0
        );
        // in and out, cubic: slow at both ends, half in the middle
        let e = ch(4, &[(0.0, 0.0), (100.0, 1.0)], &[]);
        assert!((at(&e, 50.0).unwrap()[0] - 0.5).abs() < 1e-5 && at(&e, 25.0).unwrap()[0] < 0.1);
        // a Bezier without control points is a line; with the usual soft start it lags behind the line
        assert!(
            (at(&ch(3, &[(0.0, 0.0), (200.0, 1.0)], &[]), 50.0).unwrap()[0] - 0.25).abs() < 1e-5
        );
        let b = at(
            &ch(3, &[(0.0, 0.0), (200.0, 1.0)], &[(84.0, 0.0), (200.0, 1.0)]),
            100.0,
        )
        .unwrap()[0];
        assert!(b > 0.0 && b < 0.5, "{b}");
    }
}
