//! The head-up display's picture: the display's second screen (`Display_HUD`, 480x240), which the driver display
//! draws and the HUD unit only projects. What shows when is the display's own table state machine and its HUD view
//! controllers, read once from its program (the private ledger's HUD rules); what is ours is marked OURS.
//! Done: the three layouts, on/off, the mirror, speed and unit, the turn (the head unit's items 8, 9, 10), the
//! incoming call, and for layouts 2 and 3 the cruise icons with the set speed, the time gap and the distance alert.
//! Not done: road signs and the general tell-tales, the cruise warnings, layout 1's cruise block, the adjust,
//! calibration and test pictures, the collision warning, every fade and the icons' animations.
use crate::board::{Board, Item};
use crate::widgets::{Set, Values};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq)]
pub struct Hud {
    /// GHUD_TypeChangeMsg: 1 `SC_HUD` (336x112), 2 `SC_HUD_v2` (436x177), 3 `SC_HUD_v3` (352x143)
    pub layout: u8,
    /// LinIf_ActvnOfHUDIllmnMsg: available and lit
    pub on: bool,
    /// HUDMirrorMsg: false is the picture as the scene stores it, mirrored left to right (for the optics)
    pub unmirrored: bool,
    /// GHUD_TBTMsg (availability 0, status 2 or 3). None: OURS, on while the head unit has sent a turn text or picture
    pub nav: Option<bool>,
    /// GHUD_PhoneMsg. None: OURS, on while the head unit shows an incoming call (notification template 1)
    pub phone: Option<bool>,
    /// GHUD_CruiseStateMsg: 0 none, 1 CC, 2 SL, 3, 4, 10, 11 ACC, 5 TJA, 6..9 and 12..15 Pilot Assist
    pub cruise: u8,
    /// GHUD_SetSpeedMsg: the number, and its state (1..3 white, 4 grey)
    pub set_speed: Option<(u32, u8)>,
    /// GHUD_TimeGapMsg: 1..5 bars, 0 none
    pub time_gap: u8,
    /// GHUD_DistanceAlertMsg: 1..100, 0 none
    pub distance_alert: u8,
    /// given by hand in place of the head unit's: the turn's items (8 text, 9 and 10 pictures) and the call's texts
    pub turn: Option<Vec<Item>>,
    pub call: Option<[String; 3]>,
}

impl Default for Hud {
    fn default() -> Hud {
        Hud {
            layout: 2,
            on: true,
            unmirrored: true,
            nav: None,
            phone: None,
            cruise: 0,
            set_speed: None,
            time_gap: 0,
            distance_alert: 0,
            turn: None,
            call: None,
        }
    }
}

/// A picture the head unit sent (a file of the run folder's `dim/`), or one named by hand with its whole path.
/// The display logs a size it does not expect and draws the picture all the same (read).
fn picture(run: &std::path::Path, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let path = run.join("dim").join(name);
    let time = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    Some(format!("File:{}|{time}", path.display()))
}

/// The speed as the HUD writes it: whole, three figures at most; nothing when it is not available (no dashes)
pub fn speed_text(speed: Option<f32>) -> String {
    speed
        .map(|v| format!("{}", (v.max(0.0).round() as u32).min(999)))
        .unwrap_or_default()
}

/// The cruise icons: (the tell-tale that is lit, its switcher and index)
pub fn cruise_icon(state: u8) -> Option<(&'static str, Option<(&'static str, f32)>)> {
    let acc = |i: f32| {
        Some((
            "TelltaleWidget2D_GHUD_ACCIcons",
            Some(("SwitcherWidget2D_GHUD_ACCIcons", i)),
        ))
    };
    let pa = |i: f32| {
        Some((
            "TelltaleWidget2D_GHUD_PAIcons",
            Some(("SwitcherWidget2D_GHUD_PAIcons", i)),
        ))
    };
    match state {
        1 => Some(("TelltaleWidget2D_GHUD_CCIcon", None)),
        2 => Some(("TelltaleWidget2D_GHUD_SLIcon", None)),
        3 => acc(0.0),
        4 => acc(1.0),
        11 => acc(2.0),
        10 => acc(3.0),
        5 => Some(("TelltaleWidget2D_GHUD_TJAIcon", None)),
        7 => pa(0.0),
        6 => pa(1.0),
        9 => pa(2.0),
        8 => pa(3.0),
        12 => pa(4.0),
        13 => pa(5.0),
        14 => pa(6.0),
        15 => pa(7.0),
        _ => None,
    }
}

/// The library keeps the cruise icons' groups at scale 0, and an animation brings a family in when it changes
/// (read). This names the one whose end state shows the lit family. INFERRED: that the "from right" one is it;
/// the slide itself is not played.
pub fn cruise_animation(h: &Hud) -> Option<String> {
    let family = match cruise_icon(h.cruise)?.0 {
        "TelltaleWidget2D_GHUD_CCIcon" => "CC",
        "TelltaleWidget2D_GHUD_SLIcon" => "ASL",
        "TelltaleWidget2D_GHUD_ACCIcons" => "ACC",
        "TelltaleWidget2D_GHUD_TJAIcon" => "TJA",
        _ => "PA",
    };
    match (h.on, h.layout) {
        (true, 2) => Some(format!("HUD_CC_{family}_FromRight_v2")),
        (true, 3) => Some(format!("HUD_CC_{family}_FromRight_v3")),
        _ => None,
    }
}

/// The distance alert's strength: 40 per cent up to 20, the value + 20 up to 80, all of it up to 100, nothing above
pub fn alert_alpha(data: u8) -> f32 {
    match data {
        0 => 0.0,
        1..=20 => 0.4,
        21..=80 => (f32::from(data) + 20.0) / 100.0,
        81..=100 => 1.0,
        _ => 0.0,
    }
}

pub fn put(
    h: &Hud,
    speed: Option<f32>,
    mph: bool,
    b: &Board,
    run: &std::path::Path,
    v: &mut Values,
    shown: &mut HashSet<String>,
) {
    // a layout number the display does not know shows nothing (read)
    let suffix = match h.layout {
        1 => "",
        2 => "_v2",
        3 => "_v3",
        _ => return,
    };
    let main = format!("Scene2D_HUDMain{suffix}");
    shown.insert(main.clone());
    // the stored picture is mirrored; the message turns that off
    v.scale(
        &main,
        "TransformationWidget2D_RootNodeScale",
        if h.unmirrored { 1.0 } else { -1.0 },
        1.0,
    );
    let mut parts: Vec<(&str, String)> = vec![];
    // what the head unit sent, or what was given by hand
    let turn: &[Item] = h.turn.as_deref().unwrap_or(&b.turn);
    let text = |id: u32| {
        turn.iter()
            .find(|i| i.id == id)
            .map_or("", |i| i.text.as_str())
    };
    let pic = |id: u32| {
        turn.iter()
            .find(|i| i.id == id)
            .and_then(|i| picture(run, &i.picture))
    };
    let (arrow, lanes) = (pic(9), pic(10));
    let call = h.call.clone().or_else(|| {
        b.notes
            .iter()
            .rev()
            .find(|n| n.template == 1)
            .map(|n| [1, 2, 3].map(|id| Board::text(&n.items, id).to_string()))
    });
    if h.on {
        // the composed picture: speed always; the rest of the left block by layout
        let base = if h.layout == 2 {
            "Scene2D_HUDBase_v2"
        } else {
            "Scene2D_HUDBase"
        };
        parts.push(("TelltaleWidget2D_HUDBase", base.into()));
        v.text(base, "TextEffectWidget2D_HUDSpeedValue", &speed_text(speed));
        // 0 km/h, 1 mph, 2 neither (no speed); layout 1 also hides the unit under a distance alert
        let hide_unit = speed.is_none() || (h.layout == 1 && h.distance_alert != 0);
        v.set(
            base,
            "SwitcherWidget2D_HUDSpeedUnit",
            if hide_unit {
                2.0
            } else {
                f32::from(u8::from(mph))
            },
        );
        if h.layout == 1 {
            // layout 1: the time gap in place of the cruise block (which is not done)
            if h.time_gap != 0 {
                parts.push(("TelltaleWidget2D_HUD_TimeGap", "Scene2D_HUD_TimeGap".into()));
            }
        } else {
            let cruise = format!("Scene2D_HUD_Cruise{suffix}");
            parts.push(("TelltaleWidget2D_HUD_Cruise", cruise.clone()));
            parts.push(("TelltaleWidget2D_HUD_TimeGap", "Scene2D_HUD_TimeGap".into()));
            parts.push((
                "TelltaleWidget2D_HUD_Distance_Alert",
                "Scene2D_HUD_Distance_Alert_v2".into(),
            ));
            let lit = cruise_icon(h.cruise);
            for t in [
                "TelltaleWidget2D_GHUD_CCIcon",
                "TelltaleWidget2D_GHUD_SLIcon",
                "TelltaleWidget2D_GHUD_ACCIcons",
                "TelltaleWidget2D_GHUD_TJAIcon",
                "TelltaleWidget2D_GHUD_PAIcons",
            ] {
                v.on(&cruise, t, lit.is_some_and(|l| l.0 == t));
            }
            if let Some((_, Some((switcher, index)))) = lit {
                v.set(&cruise, switcher, index);
            }
            // (the library keeps each icon group at scale 0: `cruise_animation` brings the lit one in)
            let number = h.set_speed.filter(|s| s.1 != 0);
            v.text(
                &cruise,
                "TextEffectWidget2D_GHUD_SetSpeed",
                &number.map(|s| s.0.min(999).to_string()).unwrap_or_default(),
            );
            let grey = if number.is_some_and(|s| s.1 == 4) {
                0.584
            } else {
                1.0
            };
            v.color(
                &cruise,
                "TextEffectWidget2D_GHUD_SetSpeed",
                [grey, grey, grey, 1.0],
            );
            // The icons make room for the number: 20 to the left in layout 2, 10 up in layout 3. OURS in one
            // point: the reading of the program has the two cases the other way round (moved without a number),
            // but only this way the icon clears the number in both layouts
            let (x, y) = match (number.is_some(), h.layout) {
                (false, _) => (0.0, 0.0),
                (true, 2) => (-20.0, 0.0),
                (true, _) => (0.0, -10.0),
            };
            v.at(&cruise, "TransformationWidget2D_Cruise_Icon", x, y);
            // the small speed-limit sign beside the number comes from the road-sign messages: not done, so none
            v.text(&cruise, "ImageEffectWidget2D_SLA_Icon", "");
            let alert = "Scene2D_HUD_Distance_Alert_v2";
            v.on(
                alert,
                "TelltaleWidget2D_Group_HUD_Distance_Alert",
                h.distance_alert != 0,
            );
            v.nodes.push((
                alert.into(),
                "_GHUD_ DistanceAlert".into(),
                Set::Alpha(alert_alpha(h.distance_alert)),
            ));
        }
        v.set(
            "Scene2D_HUD_TimeGap",
            "SwitcherWidget2D_HUDTimeGap",
            if (1..=5).contains(&h.time_gap) {
                f32::from(h.time_gap)
            } else {
                0.0
            },
        );
        // the right block: a call alone, else the turn (the road signs would stand beside it)
        let phone = h.phone.unwrap_or(call.is_some())
            && call
                .as_ref()
                .is_some_and(|c| c.iter().any(|t| !t.is_empty()));
        let nav = h.nav.unwrap_or(!text(8).is_empty() || arrow.is_some());
        if phone {
            let s = format!("Scene2D_HUD_Phone{suffix}");
            let c = call.unwrap_or_default();
            v.text(&s, "TextEffectWidget2D_HUD_Phone_Name", &c[0]);
            v.text(&s, "TextEffectWidget2D_HUD_Phone_LeftButton", &c[1]);
            v.text(&s, "TextEffectWidget2D_HUD_Phone_RightButton", &c[2]);
            // OURS: the buttons' texts stand in the widget's box (120x17), not the brush's (120x32); only so they
            // clear the line under them
            for w in [
                "TextEffectWidget2D_HUD_Phone_LeftButton",
                "TextEffectWidget2D_HUD_Phone_RightButton",
            ] {
                v.texts.insert(format!("{s}/{w}.Box"), "120,17".into());
            }
            v.on(&s, "TelltaleWidget2D_HUDPhoneVisibility", true);
            // the left button is the chosen one until the steering wheel's keys move it; the line under it is as
            // wide as its text (the text's width / 80). OURS: the width is estimated from the letters, 11 a letter
            v.set(&s, "SwitcherWidget2D_HUD_Phone_Button_Select", 0.0);
            v.scale(
                &s,
                "TransformationWidget2D_UnderDividerScale",
                (c[1].chars().count() as f32 * 11.0 / 80.0).min(1.5),
                1.0,
            );
            v.at(
                &s,
                "TransformationWidget2D_UnderDividerPosition",
                41.0,
                if h.layout == 3 { 4.0 } else { 1.0 },
            );
            parts.push(("TelltaleWidget2D_HUD_Phone", s));
        } else if nav {
            let s = format!("Scene2D_HUD_Navigation_TBT{suffix}");
            // with lanes (an item 10 that holds something) the first of the two boxes, else the second
            let with_lanes = lanes.is_some();
            v.set(
                &s,
                "SwitcherWidget2D_HUDTemplate_Choice",
                if with_lanes { 0.0 } else { 1.0 },
            );
            v.text(&s, "TextEffectWidget2D_HUDT11_Item8", text(8));
            let arrow = arrow.unwrap_or_default();
            v.text(
                &s,
                "ImageEffectWidget2D_HUDT11_Item9_3",
                if with_lanes { &arrow } else { "" },
            );
            v.text(
                &s,
                "ImageEffectWidget2D_HUDT11_Item9_2",
                if with_lanes { "" } else { &arrow },
            );
            v.text(
                &s,
                "ImageEffectWidget2D_HUDT11_Item10_3",
                lanes.as_deref().unwrap_or(""),
            );
            parts.push(("TelltaleWidget2D_HUD_Nav_TBT", s));
        }
    }
    // the main scene mirrors the machine: a part's tell-tale is lit while its scene shows
    for t in [
        "TelltaleWidget2D_HUDBase",
        if h.layout == 1 {
            "TelltaleWidget2D_HUD_Distance_Alert_Cruise"
        } else {
            "TelltaleWidget2D_HUD_Cruise"
        },
        "TelltaleWidget2D_HUD_TimeGap",
        if h.layout == 1 {
            "TelltaleWidget2D_HUD_TimeGap"
        } else {
            "TelltaleWidget2D_HUD_Distance_Alert"
        },
        "TelltaleWidget2D_HUD_Cruise_Warnings",
        "TelltaleWidget2D_HUD_Telltales",
        "TelltaleWidget2D_HUD_Phone",
        "TelltaleWidget2D_HUD_Nav_TBT",
        "TelltaleWidget2D_HUD_AftermarketCal",
        "TelltaleWidget2D_HUD_Ergosettings",
        "TelltaleWidget2D_HUD_TestMode",
    ] {
        v.on(&main, t, parts.iter().any(|p| p.0 == t));
    }
    shown.extend(parts.into_iter().map(|p| p.1));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(h: &Hud, b: &Board) -> (Values, HashSet<String>) {
        let (mut v, mut s) = (Values::default(), HashSet::new());
        put(
            h,
            Some(87.4),
            false,
            b,
            std::path::Path::new("/nonexistent"),
            &mut v,
            &mut s,
        );
        (v, s)
    }

    #[test]
    fn rules() {
        assert_eq!(speed_text(Some(87.4)), "87");
        assert_eq!(speed_text(None), "");
        assert_eq!(
            cruise_icon(10),
            Some((
                "TelltaleWidget2D_GHUD_ACCIcons",
                Some(("SwitcherWidget2D_GHUD_ACCIcons", 3.0))
            ))
        );
        assert_eq!(cruise_icon(0), None);
        assert_eq!(
            (
                alert_alpha(20),
                alert_alpha(50),
                alert_alpha(90),
                alert_alpha(101)
            ),
            (0.4, 0.7, 1.0, 0.0)
        );
        // layout 2: speed, cruise, time gap and distance alert together; no call and no turn without anything sent
        let (v, s) = run(&Hud::default(), &Board::default());
        for name in [
            "Scene2D_HUDMain_v2",
            "Scene2D_HUDBase_v2",
            "Scene2D_HUD_Cruise_v2",
            "Scene2D_HUD_TimeGap",
            "Scene2D_HUD_Distance_Alert_v2",
        ] {
            assert!(s.contains(name), "{name}");
        }
        assert_eq!(s.len(), 5);
        assert_eq!(
            v.texts["Scene2D_HUDBase_v2/TextEffectWidget2D_HUDSpeedValue"],
            "87"
        );
        assert_eq!(
            v.numbers["Scene2D_HUDMain_v2/TelltaleWidget2D_HUD_Nav_TBT"],
            0.0
        );
        // layout 3 has no speed scene of its own; switched off, only the empty main scene stays
        let (_, s) = run(
            &Hud {
                layout: 3,
                ..Hud::default()
            },
            &Board::default(),
        );
        assert!(s.contains("Scene2D_HUDBase") && s.contains("Scene2D_HUD_Cruise_v3"));
        let (_, s) = run(
            &Hud {
                on: false,
                ..Hud::default()
            },
            &Board::default(),
        );
        assert_eq!(s.len(), 1);
        assert!(run(
            &Hud {
                layout: 7,
                ..Hud::default()
            },
            &Board::default()
        )
        .1
        .is_empty());
        // a turn text from the head unit shows the turn, without lanes; a call hides it
        let mut b = Board::default();
        b.turn.push(Item {
            id: 8,
            kind: 1,
            text: "300 m".into(),
            ..Default::default()
        });
        let (v, s) = run(&Hud::default(), &b);
        assert!(s.contains("Scene2D_HUD_Navigation_TBT_v2"));
        assert_eq!(
            v.numbers["Scene2D_HUD_Navigation_TBT_v2/SwitcherWidget2D_HUDTemplate_Choice"],
            1.0
        );
        let (_, s) = run(
            &Hud {
                call: Some(["Anna".into(), "Answer".into(), "Decline".into()]),
                ..Hud::default()
            },
            &b,
        );
        assert!(s.contains("Scene2D_HUD_Phone_v2") && !s.contains("Scene2D_HUD_Navigation_TBT_v2"));
        // the car's own word wins over what was sent
        assert!(!run(
            &Hud {
                nav: Some(false),
                ..Hud::default()
            },
            &b
        )
        .1
        .contains("Scene2D_HUD_Navigation_TBT_v2"));
    }
}
