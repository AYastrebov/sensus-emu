//! What shows when: the car's state as the display's second processor reports it, turned into the scenes the
//! display's state machine shows and the values its view controllers give the widgets. Every rule here is from the
//! display's program (one reading, nothing of it run on a display) unless it
//! says INFERRED or OURS. Not done: cruise control and speed limits, trip and odometer, consumption and range, gear
//! letters, the belt reminder, the tell-tale rows, start-up animation, fades.
use crate::widgets::Values;
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Car {
    /// DisplayModeMsg: 0 and 2 start-up, 3..8 the full display, 9 limited (the dials are off)
    pub display_mode: u8,
    /// DriverDisplayMsg: what the right dial holds. 0, 2, 3 a rev counter; 1 the eco guide; 4, 5, 9 a hybrid's rev
    /// counter; 6, 7, 8 a hybrid's power meter; 10 nothing. The second processor sends it; its names are not known.
    pub driver_display: u8,
    /// km/h, as the car indicates it; None: not available
    pub speed: Option<f32>,
    pub mph: bool,
    /// PointerLengthMsg: 1 the short lit needle, 2 the long chrome one; None: as the library has it
    pub needle: Option<u8>,
    /// TurnIndicatorMsg: 1 left, 2 right, 3 both; the blinking is the sender's
    pub turn: u8,
    pub rpm: f32,
    /// MaxEngineSpeedMsg: up to 6000 the display takes the car for a diesel
    pub max_rpm: f32,
    /// per cent
    pub fuel: Option<f32>,
    pub low_fuel: bool,
    /// GearBoxTypeMsg: 0 manual, 1 automatic, 3 and 4 shift by wire
    pub gearbox: u8,
    /// a hybrid's power in per cent of the scale, below 0 it charges; where the engine would start; battery level
    pub power: Option<f32>,
    pub engine_start: f32,
    pub battery: Option<f32>,
    /// UsageModeMsg: 12 a green READY, 13 a white one, 1, 2, 11 a dark one
    pub usage_mode: u8,
    /// EcoMeterMsg: 0..100
    pub eco: Option<f32>,
    pub clock: Option<(u8, u8)>,
    /// degrees as sent, and the unit sign: 0 C, 1 F
    pub outside: Option<f32>,
    pub fahrenheit: bool,
    /// DriveDisplayBackgroundMsg: 0 nothing in the middle, 1 what plays, 2 the map
    pub background: u8,
    /// AutomaticGearIndicationMsg: 0 none, 1 P, 2 R, 3 N, 4 D, 5 M, 6 B; GearIndicationMsg: 1..13, 14 N, 15 R
    pub gear: u8,
    pub gear_number: u8,
    /// km (or miles as sent); the trip in tenths as the display shows it
    pub odometer: Option<u32>,
    pub trip: Option<f32>,
    /// average consumption and the range, as sent
    pub consumption: Option<f32>,
    pub range: Option<u32>,
    /// DriveModeHeaderDisplayMsg: 0 none, 1..11
    pub drive_mode: u8,
    /// LightIndicator (the first place of the tell-tale row): 0 none, 1..7 a picture of the library
    pub lights: u8,
    /// tell-tales that are lit: mil, tyre, fogfront, fogrear, and the nine that take the free places in turn
    /// (abl, escoff, oil, seatbelt, foh, adblue, coolant, malfunction, limited)
    pub telltales: Vec<String>,
    /// the cruise control's set speed while it is active
    pub cruise: Option<f32>,
}

impl Default for Car {
    fn default() -> Car {
        Car {
            display_mode: 6,
            driver_display: 0,
            speed: Some(0.0),
            mph: false,
            needle: None,
            turn: 0,
            rpm: 0.0,
            max_rpm: 8000.0,
            fuel: Some(50.0),
            low_fuel: false,
            gearbox: 1,
            power: Some(0.0),
            engine_start: 50.0,
            battery: Some(50.0),
            usage_mode: 13,
            eco: Some(0.0),
            clock: None,
            outside: None,
            fahrenheit: false,
            background: 0,
            gear: 0,
            gear_number: 0,
            odometer: None,
            trip: None,
            consumption: None,
            range: None,
            drive_mode: 0,
            lights: 0,
            telltales: vec![],
            cruise: None,
        }
    }
}

/// The speed needle's value (LeftDialViewController): km/h as they are up to 200, 0.67 of each above, at most 240;
/// miles as they are, at most 160.
pub fn speed_value(v: f32, mph: bool) -> f32 {
    if mph {
        v.clamp(0.0, 160.0)
    } else if v <= 200.0 {
        v.max(0.0)
    } else {
        (200.0 + (v - 200.0) * 0.67).min(240.0)
    }
}

/// A hybrid's rev counter is not linear (RightDialRPMHybridViewController).
pub fn hybrid_rpm_value(rpm: f32) -> f32 {
    if rpm <= 2000.0 {
        rpm * 0.7975
    } else if rpm <= 4000.0 {
        1595.0 + (rpm - 2000.0) * 1.065
    } else if rpm <= 6000.0 {
        3725.0 + (rpm - 4000.0) * 1.069
    } else {
        5863.0 + (rpm - 6000.0) * 1.0685
    }
}

/// The scenes the state machine shows (MainGuiStateMachine12Inch).
pub fn scenes(car: &Car) -> HashSet<String> {
    let mut s: Vec<&str> = vec![];
    match car.display_mode {
        0 | 2 => s.push("Scene_Startup"),
        3..=9 => {
            s.extend([
                "Scene_Notification",
                "Scene_ExternalNotificationMask",
                "Scene_ClokTelltaleTemp",
            ]);
            if car.display_mode != 9 {
                s.extend([
                    "Scene_LeftDial",
                    "Scene_LeftDialBase",
                    "Scene_LeftCenterSpeed",
                    "Scene_LeftDialTicksKMH",
                    "Scene_LeftDialTicksMPH",
                    "Scene_LeftDialCruiseControlSweep",
                    "Scene_LeftDialCruiseControl",
                ]);
                s.extend([
                    "Scene_CarModeDynoVehiConfig",
                    "Scene_RightDial",
                    "Scene_RightDialBase",
                    "Scene_RightDialCenterBottom",
                ]);
                match car.driver_display {
                    0 | 2 | 3 => s.extend([
                        "Scene_RightDialRPM",
                        "Scene_RightDialRPM_Petrol",
                        "Scene_RightDialRPM_Diesel",
                    ]),
                    1 => s.push("Scene_RightDialEcoGuide"),
                    4 | 5 | 9 => s.extend(["Scene_RightDialRPMHybrid", "Scene_BatteryGauge"]),
                    6..=8 => s.extend(["Scene_RightDialHybrid", "Scene_BatteryGauge"]),
                    _ => {}
                }
                match car.background {
                    1 => s.push("Scene2D_Template3_NowPlaying"),
                    2 => s.push("Scene2D_VideoArea"),
                    _ => {}
                }
            }
        }
        _ => {}
    }
    s.into_iter().map(str::to_string).collect()
}

pub fn values(car: &Car) -> Values {
    let mut v = Values::default();
    let fmt = if car.mph { 1.0 } else { 0.0 };
    let shown_speed = |kmh: f32| if car.mph { kmh / 1.609_344 } else { kmh };

    // --- the left dial (LeftDialViewController, DialSpeed) ---
    let d = "Scene_LeftDial";
    v.on(d, "TelltaleWidget2D_TicksKMH", !car.mph);
    v.on(d, "TelltaleWidget2D_TicksMPH", car.mph);
    let value = speed_value(shown_speed(car.speed.unwrap_or(0.0)), car.mph);
    let max = if car.mph { 160.0 } else { 240.0 };
    for w in ["CustomTubeWidget2D_Needle", "CustomTubeWidget2D_SpeedSweep"] {
        v.set(d, &format!("{w}.MaximumValue"), max);
        v.set(d, w, value);
    }
    v.on(d, "TelltaleWidget2D_Needle", car.speed.is_some());
    v.on(d, "TelltaleWidget2D_SpeedSweepAbove", car.speed.is_some());
    if let Some(n @ 1..=2) = car.needle {
        v.set(d, "SwitcherWidget2D_Needle", f32::from(n - 1));
    }
    // the lit arc: its masked picture up to 93 degrees of the needle's way, the plain one above
    v.set(
        d,
        "SwitcherWidget2D_TubeSweep",
        if value / max * 270.0 > 93.0 { 1.0 } else { 0.0 },
    );
    v.on(d, "TelltaleWidget2D_SpeedWarning", false);
    v.set(d, "SwitcherWidget2D_SpeedScaleUnit", 2.0); // the label of a second unit: none without its messages
    v.on(
        "Scene_LeftDialCruiseControlSweep",
        "TelltaleWidget2D_LeftIndicator",
        car.turn & 1 != 0,
    );
    v.on(
        "Scene_LeftDialTicksKMH",
        "TelltaleWidget2D_SpeedKmh260",
        true,
    );

    // --- the speed in figures (LeftCenterSpeedViewController) ---
    let c = "Scene_LeftCenterSpeed";
    match car.speed {
        Some(kmh) => {
            v.text(
                c,
                "TextEffectWidget2D_SpeedValue",
                &format!("{}", shown_speed(kmh).round() as i32),
            );
            v.set(c, "SwitcherWidget2D_DigitalSpeedUnit", fmt);
        }
        None => {
            v.text(c, "TextEffectWidget2D_SpeedValue", "");
            v.set(c, "SwitcherWidget2D_DigitalSpeedUnit", 2.0);
        }
    }
    // on from the controller's start (read); the start-up animations hold its group off until the full display
    v.on(c, "TelltaleWidget2D_LeftCenterSpeed", true);
    v.on(c, "TelltaleWidget2D_ContrarySpeed", false);
    v.set(c, "SwitcherWidget2D_ContrarySpeedUnit", 2.0);

    // --- the right dial's frame (RightDialViewController) ---
    let r = "Scene_RightDial";
    let hybrid = matches!(car.driver_display, 4..=9);
    v.on(
        r,
        "TelltaleWidget2D_RightDialDriveMode",
        car.driver_display < 10,
    );
    v.on(r, "TelltaleWidget2D_BatteryGauge", hybrid);
    v.on(r, "TelltaleWidget2D_ReducedPHEVMeter", false);
    v.set(r, "SwitcherWidget2D_RegenIndication", 0.0);

    // --- the rev counter (RightDialRPMViewController and its petrol and diesel tick scenes) ---
    if matches!(car.driver_display, 0 | 2 | 3) {
        let p = "Scene_RightDialRPM";
        let diesel = car.max_rpm <= 6000.0;
        let top = if diesel { 6000.0 } else { 8000.0 };
        for w in ["TubeWidget2D_RpmNeedle", "TubeWidget2D_RpmSweep"] {
            v.set(p, &format!("{w}.MaximumValue"), top);
            v.set(p, w, car.rpm);
        }
        v.on(p, "TelltaleWidget2D_RightDialRPMPetrol", !diesel);
        v.on(p, "TelltaleWidget2D_RightDialRPMDiesel", diesel);
        v.on(
            p,
            "TelltaleWidget2D_StaticMask",
            car.rpm <= if diesel { 2100.0 } else { 2800.0 },
        );
        if let Some(n @ 1..=2) = car.needle {
            v.set(p, "SwitcherWidget2D_RpmNeedle", f32::from(n - 1));
        }
        for (s, w) in [
            (
                "Scene_RightDialRPM_Petrol",
                "SwitcherWidget2D_PetrolSpeedTickMarks",
            ),
            (
                "Scene_RightDialRPM_Diesel",
                "SwitcherWidget2D_DieselSpeedTickMarks",
            ),
        ] {
            v.set(s, w, fmt);
            for t in ["", "_White", "_Grey"] {
                v.on(s, &format!("TelltaleWidget2D_StopStartIndicator{t}"), false);
            }
        }
    }
    // --- the eco guide (RightDialEcoGuideViewController) ---
    if car.driver_display == 1 {
        let p = "Scene_RightDialEcoGuide";
        v.on(p, "TelltaleWidget2D_Ticks", true);
        v.on(p, "TelltaleWidget2D_EcoMeterNeedle", car.eco.is_some());
        v.set(p, "TubeWidget2D_EcoMeterNeedle", car.eco.unwrap_or(0.0));
        v.on(p, "TelltaleWidget2D_EcoMeterGreenSweep", false);
        v.on(p, "TelltaleWidget2D_EcoMeterGreenSweepMask", false);
        v.on(
            p,
            "TelltaleWidget2D_StaticMask",
            car.eco.unwrap_or(0.0) <= 29.0,
        );
        v.on(p, "TelltaleWidget2D_EcoGradeNeedle", false);
        v.on(p, "TelltaleWidget2D_Coasting", false);
        for t in ["", "_White", "_Grey"] {
            v.on(p, &format!("TelltaleWidget2D_StopStartIndicator{t}"), false);
        }
        if let Some(n @ 1..=2) = car.needle {
            v.set(p, "SwitcherWidget2D_EcoMeterNeedle", f32::from(n - 1));
        }
    }
    // --- a hybrid's rev counter ---
    if matches!(car.driver_display, 4 | 5 | 9) {
        let p = "Scene_RightDialRPMHybrid";
        let x = hybrid_rpm_value(car.rpm);
        v.set(p, "TubeWidget2D_RpmNeedle", x);
        v.set(p, "TubeWidget2D_RpmHybridSweep", x);
        v.on(p, "TelltaleWidget2D_TubeSweepMask", x <= 3300.0);
        v.on(p, "TelltaleWidget2D_RpmHybridSweepAbove", x != 0.0);
        if let Some(n @ 1..=2) = car.needle {
            v.set(p, "SwitcherWidget2D_RpmNeedle", f32::from(n - 1));
        }
    }
    // --- a hybrid's power meter (RightDialHybridViewController) ---
    if matches!(car.driver_display, 6..=8) {
        let p = "Scene_RightDialHybrid";
        v.on(p, "TelltaleWidget2D_TickMarks", true);
        v.on(p, "TelltaleWidget2D_HybridNeedle", car.power.is_some());
        let power = car.power.unwrap_or(0.0);
        let needle = if power >= 0.0 {
            40.75 + power / 100.0 * 181.5
        } else {
            40.75 + power / 100.0 * 40.75
        };
        v.set(p, "TubeWidget2D_HybridNeedle", needle);
        v.on(
            p,
            "TelltaleWidget2D_RechargeFill",
            car.power.is_some() && power < 0.0,
        );
        v.on(p, "TelltaleWidget2D_TubeSweepMask", needle <= 90.0);
        v.set(p, "TubeWidget2D_EngineStartNeedle", car.engine_start);
        v.set(p, "TubeWidget2D_EngineStartSweep", car.engine_start);
        v.on(p, "TelltaleWidget2D_EngineStartNeedle", true);
        v.on(p, "TelltaleWidget2D_EngineStartSweep", true);
        for w in [
            "TransformationWidget2D_Flash",
            "TransformationWidget2D_Drop",
        ] {
            v.set(p, &format!("{w}.Rotation"), 90.0 - car.engine_start * 1.8);
        }
        v.on(p, "TelltaleWidget2D_RegenMaxSweep", false);
        v.set(p, "SwitcherWidget2D_Flash", 0.0);
        v.set(p, "SwitcherWidget2D_Drop", 0.0);
        v.set(
            p,
            "SwitcherWidget2D_Ready",
            match car.usage_mode {
                1 | 2 | 11 => 0.0,
                12 => 2.0,
                13 => 1.0,
                _ => 3.0,
            },
        );
        v.on(p, "TelltaleWidget2D_Drop", true);
        if let Some(n @ 1..=2) = car.needle {
            v.set(p, "SwitcherWidget2D_HybridNeedle", f32::from(n - 1));
        }
    }
    if hybrid {
        let b = "Scene_BatteryGauge";
        v.set(b, "TubeWidget2D_Sweep", 100.0 - car.battery.unwrap_or(0.0));
        v.on(b, "TelltaleWidget2D_One", car.battery.is_some());
        v.on(b, "TelltaleWidget2D_Ticks", true);
        v.on(b, "TelltaleWidget2D_Sweep", car.battery.is_some());
        v.on(b, "TelltaleWidget2D_BatteryIcon", true);
        v.on(b, "TelltaleWidget2D_ChargeHoldSweep", false);
    }

    // --- under the right dial (RightDialCenterBottomViewController) ---
    let b = "Scene_RightDialCenterBottom";
    v.set(b, "TubeWidget2D_FuelSweep", car.fuel.unwrap_or(0.0));
    v.set(
        b,
        "SwitcherWidget2D_FuelIcon",
        if car.low_fuel { 1.0 } else { 0.0 },
    );
    v.on(b, "TelltaleWidget2D_RightIndicator", car.turn & 2 != 0);
    v.set(
        b,
        "SwitcherWidget2D_GearSelection",
        match car.gearbox {
            0 => 0.0,
            1 | 2 => 1.0,
            3 | 4 => 2.0,
            _ => 3.0,
        },
    );
    // the gear (Gear12): texts are empty until the car names a gear
    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    const GREY: [f32; 4] = [0.8588, 0.8588, 0.8588, 1.0];
    let number = match car.gear_number {
        0 => String::new(),
        n @ 1..=13 => n.to_string(),
        14 => "N".into(),
        _ => "R".into(),
    };
    match car.gearbox {
        0 => {
            v.text(b, "TextEffectWidget2D_ManualMainGear", &number);
            v.set(b, "SwitcherWidget2D_ShiftIndication", 0.0);
            v.on(b, "TelltaleWidget2D_Background", true);
            for w in [
                "TextEffectWidget2D_TargetUpIndication",
                "TextEffectWidget2D_TargetDownIndication",
            ] {
                v.text(b, w, "");
            }
        }
        1 | 2 => {
            let lit = (1..=6).contains(&car.gear);
            // the four letters: the chosen one white, full size and 2 to the left; the others grey and small.
            // Places for the plain automatic (type 1); the shift-by-wire pattern of type 2 has its own (not done).
            let ys: [f32; 4] = match car.gear {
                1 => [202.0, 247.0, 277.0, 307.0],
                2 => [202.0, 232.0, 277.0, 307.0],
                3 => [202.0, 232.0, 262.0, 307.0],
                4 => [202.0, 232.0, 262.0, 292.0],
                _ => [202.0, 237.0, 272.0, 307.0],
            };
            let full = [(1.0, 1.0), (1.0, 1.0), (1.03, 1.0), (1.027, 1.0)];
            for (i, l) in ["P", "R", "N", "D"].iter().enumerate() {
                let chosen = usize::from(car.gear) == i + 1;
                v.text(
                    b,
                    &format!("TextEffectWidget2D_Gear{l}"),
                    if lit { l } else { "" },
                );
                v.color(
                    b,
                    &format!("TextEffectWidget2D_Gear{l}"),
                    if chosen { WHITE } else { GREY },
                );
                v.at(
                    b,
                    &format!("TransformationWidget2D_Position{l}"),
                    if chosen { 1127.0 } else { 1129.0 },
                    ys[i],
                );
                let s = if chosen { full[i] } else { (0.565, 0.565) };
                v.scale(b, &format!("TransformationWidget2D_Scale{l}"), s.0, s.1);
            }
            v.on(b, "TelltaleWidget2D_Sign", lit && car.gearbox == 1);
            v.on(b, "TelltaleWidget2D_GroupB", lit && car.gearbox == 2);
            v.set(
                b,
                "SwitcherWidget2D_Pattern",
                if lit { f32::from(car.gearbox) } else { 0.0 },
            );
            v.on(b, "TelltaleWidget2D_GearStateM", car.gear == 5);
            v.on(b, "TelltaleWidget2D_GearArrow", false);
            v.text(
                b,
                "TextEffectWidget2D_AutomaticMainGear",
                if car.gear == 5 { &number } else { "" },
            );
            for w in [
                "TextEffectWidget2D_GearPlus",
                "TextEffectWidget2D_GearMinus",
                "TextEffectWidget2D_AutomaticMainGear",
            ] {
                v.color(b, w, if car.gear == 5 { WHITE } else { GREY });
            }
            v.at(
                b,
                "TransformationWidget2D_CommonAnimation",
                if car.gear == 5 { 12.0 } else { 0.0 },
                0.0,
            );
            v.at(b, "TransformationWidget2D_PositionUpArrow", 1076.0, 214.0);
            v.at(b, "TransformationWidget2D_PositionMainGear", 1063.0, 238.0);
        }
        _ => {}
    }
    let header = match car.drive_mode {
        4 => 3,
        h @ 1..=11 => h,
        _ => 0,
    };
    v.set(b, "SwitcherWidget2D_DriveMode_Headers", f32::from(header));
    v.at(
        b,
        "TransformationWidget2D_GearPositionShifter",
        0.0,
        if header != 0 {
            0.0
        } else if matches!(car.gearbox, 3 | 4) {
            5.0
        } else {
            9.0
        },
    );
    // consumption and range (the average of trip 1 is the type the display starts with)
    v.on(b, "TelltaleWidget2D_FC", car.consumption.is_some());
    v.text(
        b,
        "TextEffectWidget2D_FCValue",
        &car.consumption.map_or(String::new(), |c| format!("{c:.1}")),
    );
    v.set(b, "SwitcherWidget2D_AFCLabel", 0.0);
    v.set(
        b,
        "SwitcherWidget2D_FCUnit",
        if car.mph { 2.0 } else { 0.0 },
    );
    v.on(b, "TelltaleWidget2D_DTE", car.range.is_some());
    v.text(
        b,
        "TextEffectWidget2D_DteValue",
        &car.range.map_or(String::new(), |r| r.to_string()),
    );
    v.set(b, "SwitcherWidget2D_DteUnit", fmt);
    v.set(b, "SwitcherWidget2D_DTEHybrid", 2.0);

    // --- odometer, trip and cruise control on the left dial (LeftDialCruiseControlSweep's controller) ---
    let l = "Scene_LeftDialCruiseControlSweep";
    let odo = car.odometer.map_or(String::new(), |o| o.to_string());
    v.text(l, "TextEffectWidget2D_OdoValue", &odo);
    v.text(l, "TextEffectWidget2D_OdoValue_Pos2", &odo);
    v.set(
        l,
        "SwitcherWidget2D_OdoPostion",
        match (car.odometer, car.trip) {
            (None, _) => 0.0,
            (Some(_), Some(_)) => 1.0,
            (Some(_), None) => 2.0,
        },
    );
    v.set(l, "SwitcherWidget2D_OdoUnit", fmt);
    v.text(
        l,
        "TextEffectWidget2D_TripValue",
        &car.trip.map_or(String::new(), |t| format!("{t:.1}")),
    );
    v.set(
        l,
        "SwitcherWidget2D_TripLabel",
        if car.trip.is_some() { 0.0 } else { 2.0 },
    );
    v.set(
        l,
        "SwitcherWidget2D_TripUnit",
        if car.trip.is_some() { fmt } else { 2.0 },
    );
    v.on(l, "TelltaleWidget2D_TripLabelValue", car.trip.is_some());
    v.on(
        l,
        "TelltaleWidget2D_TripMeter",
        car.odometer.is_some() || car.trip.is_some(),
    );
    v.at(l, "TransformationWidget2D_TripMeter", 0.0, 0.0);
    for i in 1..=6 {
        v.on(l, &format!("TelltaleWidget2D_RestrictedKey{i}"), false);
    }
    // an active cruise control (status 7): the set speed in gold figures and its sweep on the scale
    v.on(l, "TelltaleWidget2D_SetSpeed", car.cruise.is_some());
    match car.cruise {
        Some(set) => {
            let bend = speed_value(shown_speed(set), car.mph);
            v.text(
                l,
                "TextEffectWidget2D_ACCDigitalSpeed",
                &format!("{}", shown_speed(set).round() as i32),
            );
            v.color(
                l,
                "TextEffectWidget2D_ACCDigitalSpeed",
                [0.8235, 0.7569, 0.553, 1.0],
            );
            v.set(l, "TubeWidget2D_CruiseSweep", bend);
            v.set(l, "SwitcherWidget2D_CruiseSweepSelection", 1.0);
            v.on(l, "TelltaleWidget2D_CruiseStaticMask", bend <= 200.0);
            v.on(l, "TelltaleWidget2D_CruiseMaskAfter120", bend < 80.0);
        }
        None => {
            v.text(l, "TextEffectWidget2D_ACCDigitalSpeed", "");
            v.set(l, "SwitcherWidget2D_CruiseSweepSelection", 0.0);
        }
    }

    // --- the top row (ClockTempTelltaleViewController) ---
    let t = "Scene_ClokTelltaleTemp";
    match car.clock {
        Some((h, m)) => {
            v.set(t, "SwitcherWidget2D_Clock", 2.0);
            v.text(t, "TextEffectWidget2D_Hours_24", &format!("{h:02}:"));
            v.text(t, "TextEffectWidget2D_Minutes_24", &format!("{m:02}"));
        }
        None => v.set(t, "SwitcherWidget2D_Clock", 0.0),
    }
    if let Some(deg) = car.outside {
        // "%Lg": no trailing zeros
        let text = if deg.fract() == 0.0 {
            format!("{deg:.0}")
        } else {
            format!("{deg:.1}")
        };
        v.text(t, "TextEffectWidget2D_TemperatureValue", &text);
    }
    v.set(
        t,
        "SwitcherWidget2D_TemperatureUnit",
        if car.fahrenheit { 1.0 } else { 0.0 },
    );
    // the tell-tale row: fixed places, and nine places the others take in the order they light
    let lit = |n: &str| car.telltales.iter().any(|x| x == n);
    v.set(
        t,
        "SwitcherWidget2D_StaticMultipleTellTalePosition1",
        if car.lights < 8 {
            f32::from(car.lights)
        } else {
            0.0
        },
    );
    v.set(t, "SwitcherWidget2D_StaticMultipleTellTalePosition2", 0.0);
    v.set(t, "SwitcherWidget2D_StaticMultipleTellTalePosition7", 0.0);
    v.set(
        t,
        "SwitcherWidget2D_StaticMultipleTellTalePosition8",
        if lit("fogfront") { 1.0 } else { 0.0 },
    );
    v.set(
        t,
        "SwitcherWidget2D_StaticMultipleTellTalePosition9",
        if lit("fogrear") { 1.0 } else { 0.0 },
    );
    v.on(t, "TelltaleWidget2D_MILIndicator", lit("mil"));
    v.on(t, "TelltaleWidget2D_TirePressureSystemFault", lit("tyre"));
    v.on(t, "TelltaleWidget2D_FCW", false);
    v.set(t, "SwitcherWidget2D_GroupTelltaleSwitch", 0.0);
    let pictures = [
        ("abl", "_ablindicator"),
        ("escoff", "_escoff"),
        ("oil", "_oilpressureindicator"),
        ("seatbelt", "_seatbeltindicator"),
        ("foh", "_fohindicator"),
        ("adblue", "_ad_blue"),
        ("coolant", "_coolant_engine_temp"),
        ("malfunction", "_system_malfunction"),
        ("limited", "_limited_power"),
    ];
    let mut slots = car
        .telltales
        .iter()
        .filter_map(|n| pictures.iter().find(|p| p.0 == n).map(|p| p.1));
    for i in 1..=9 {
        let p = slots.next();
        v.text(
            t,
            &format!("ImageEffectWidget2D_DynamicTelltale{i}"),
            &p.map_or(String::new(), |p| {
                format!("Global#Imports#PSD_Top_Telltales2#{p}")
            }),
        );
        v.on(
            t,
            &format!("TelltaleWidget2D_DynamicTelltale{i}"),
            p.is_some(),
        );
    }

    // --- the window behind the dials (NotificationViewController) ---
    let n = "Scene_Notification";
    v.on(n, "TelltaleWidget2D_NonLimitedMode", car.display_mode != 9);
    for w in [
        "TelltaleWidget2D_ClockTelltaleTemp",
        "TelltaleWidget2D_InternalNotification",
        "TelltaleWidget2D_CarModeDynoAndVehicleConfig",
        "TelltaleWidget2D_Soul",
    ] {
        v.on(n, w, true);
    }
    // the frame of an app's screen (templates) and the gyro meter: off until their views come
    for w in [
        "TelltaleWidget2D_ExternalNotifications",
        "TelltaleWidget2D_GyroMeter",
        "TelltaleWidget2D_NextSong",
        "TelltaleWidget2D_NavRouteSet",
    ] {
        v.on(n, w, false);
    }
    v.on(n, "TelltaleWidget2D_Dial_Background", car.background != 2);
    v.on(n, "TelltaleWidget2D_NowPlaying", car.background == 1);
    v
}

/// The app menu in the right dial, as the driver has it open: which tab (0 the display's own "Trip", 1.. the head
/// unit's screens in their order), which row of it (from 0) and the first row in view.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Menu {
    pub tab: usize,
    pub row: usize,
    pub top: usize,
}

impl Menu {
    /// a step at the steering wheel: across the tabs or along the rows, without wrap; four rows are in view and
    /// the list scrolls so that one more row shows beyond the chosen one (read)
    pub fn step(&mut self, b: &crate::board::Board, tabs: i32, rows: i32) {
        if tabs != 0 {
            let t = (self.tab as i32 + tabs).clamp(0, b.apps.len().min(10) as i32) as usize;
            if t != self.tab {
                *self = Menu {
                    tab: t,
                    row: 0,
                    top: 0,
                };
            }
        }
        let count = self
            .tab
            .checked_sub(1)
            .and_then(|i| b.apps.get(i))
            .map_or(0, |s| crate::board::Board::rows(s).len());
        self.row = (self.row as i32 + rows).clamp(0, count.saturating_sub(1) as i32) as usize;
        if self.row > self.top + 2 {
            self.top = (self.row - 2).min(count.saturating_sub(4));
        }
        if self.row < self.top + 1 {
            self.top = self.row.saturating_sub(1);
        }
    }
    /// what the display reports to the head unit for the chosen row: the screen's id, its app, the row's group
    pub fn chosen(&self, b: &crate::board::Board) -> Option<(u32, u32, u32)> {
        let s = b.apps.get(self.tab.checked_sub(1)?)?;
        Some((s.id, s.app, crate::board::Board::rows(s).get(self.row)?.0))
    }
}

/// The open app menu (read: hmi-templates.md, part 4, and anims.md for its opening): tabs, rows, cursor, scroll
/// bar. The first tab is the display's own trip menu: its title shows, its rows are NOT DONE (they are the
/// display's own texts and the trip computer's values), so its list stays empty. The title "Trip" is English
/// here; the display takes it from its language pack (text 880).
pub fn menu(
    car: &Car,
    b: &crate::board::Board,
    run: &std::path::Path,
    m: &Menu,
    v: &mut Values,
    shown: &mut HashSet<String>,
) {
    use crate::board::Board;
    use crate::widgets::Set;
    if !(3..=8).contains(&car.display_mode) || !b.notes.is_empty() {
        // any notification closes the menu
        return;
    }
    let s = "Scene_AppsNormal";
    shown.insert(s.into());
    let screens = &b.apps[..b.apps.len().min(10)];
    let (white, grey, dull) = ("1,1,1,1", "0.8588,0.8588,0.8588,1", "0.584,0.584,0.584,1");
    for i in 0..=10usize {
        let w = format!("Composite_TitleElement{i}/TextEffectWidget2D_Header");
        let (title, empty) = match i {
            0 => ("Trip", false),
            _ => screens
                .get(i - 1)
                .map_or(("", false), |sc| (sc.title.as_str(), sc.items.is_empty())),
        };
        v.text(s, &w, title);
        v.texts.insert(
            format!("{s}/{w}.Style"),
            format!(
                "/TextStyle:Global#TextStyles#VolvoSansGlobal_{}_26",
                if i == m.tab { "Medium" } else { "Light" }
            ),
        );
        v.texts.insert(
            format!("{s}/{w}.TextColor"),
            if i == m.tab {
                white
            } else if empty {
                dull
            } else {
                grey
            }
            .into(),
        );
    }
    let list = format!("{s}/CustomListWidget2D_AppTitle");
    v.numbers
        .insert(format!("{list}.Count"), (screens.len() + 1) as f32);
    v.numbers.insert(format!("{list}.Focus"), m.tab as f32);
    v.numbers.insert(format!("{list}.Window"), 440.0);
    v.texts
        .insert(format!("{list}.Marker"), "_App_Marker".into());
    v.texts.insert(
        format!("{list}.Strip"),
        "Group_AppTitleTranslationOffset".into(),
    );
    let rows = m
        .tab
        .checked_sub(1)
        .and_then(|i| screens.get(i))
        .map(Board::rows)
        .unwrap_or_default();
    // the list area: 0 the rows, 1 "no connection", 2 the spinner (a screen without items)
    let waiting = m.tab > 0 && rows.is_empty();
    v.set(
        s,
        "SwitcherWidget2D_ListArea",
        if waiting { 2.0 } else { 0.0 },
    );
    v.on(s, "TelltaleWidget2D_ActInd", waiting);
    v.text(s, "TextEffectWidget2D_ConnectionLost", "");
    // 0 the trip menu, 1 the head unit's rows; the trip menu's rows are not done: none of the two shows then
    v.set(
        s,
        "SwitcherWidget2D_ActiveList",
        if m.tab == 0 { -1.0 } else { 1.0 },
    );
    // the library has eleven row elements: they hold the rows from the first in view on
    let base = m.top.min(rows.len().saturating_sub(1));
    for k in 0..=10usize {
        let row = rows.get(base + k);
        let w = format!("Composite_AppListElement{k}/TextEffectWidget2D_Item1");
        v.text(s, &w, row.map_or("", |r| r.1.as_str()));
        v.texts.insert(
            format!("{s}/{w}.TextColor"),
            if base + k == m.row { white } else { grey }.into(),
        );
        let file = row.and_then(|r| unit_picture(run, &r.2, (30, 30)));
        v.text(
            s,
            &format!("Composite_AppListElement{k}/ImageEffectWidget2D_Item2"),
            file.as_deref().unwrap_or(""),
        );
    }
    let list = format!("{s}/CustomListWidget2D_AppList");
    v.numbers.insert(
        format!("{list}.Count"),
        (rows.len() - base.min(rows.len())).min(11) as f32,
    );
    v.numbers.insert(format!("{list}.Top"), 0.0);
    v.numbers
        .insert(format!("{list}.Focus"), m.row as f32 - base as f32);
    // the scroll bar: from five rows on; the thumb's length and place by the row
    let total = rows.len() as f32;
    v.on(s, "TelltaleWidget2D_Scrollbar", rows.len() >= 5);
    if rows.len() >= 5 {
        let thumb = (544.0 / total).max(34.0);
        v.numbers.insert(
            format!("{s}/TransformationWidget2D_ScrollbarScale.Scale.x"),
            1.0,
        );
        v.numbers.insert(
            format!("{s}/TransformationWidget2D_ScrollbarScale.Scale.y"),
            thumb / 136.0,
        );
        // the bar graph moves its group, which lies turned by a quarter: along its x is down the screen
        v.nodes.push((
            s.into(),
            "Group_SliderRotation".into(),
            Set::At(-(136.0 - thumb) * m.row as f32 / (total - 1.0), 0.0),
        ));
    }
}

/// A picture the unit sent, as the widgets take it ("File:<path>|<the file's time>"), if it is there and no larger
/// than its place takes: a display shows none for a larger one (read).
fn unit_picture(run: &std::path::Path, name: &str, most: (u32, u32)) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let path = run.join("dim").join(name);
    let head = std::fs::read(&path).ok()?;
    let be = |o: usize| {
        head.get(o..o + 4)
            .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
    };
    if be(16)? > most.0 || be(20)? > most.1 {
        return None;
    }
    let time = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(format!("File:{}|{time}", path.display()))
}

/// What the head unit sent for the display, into the display's own templates (read from the display's program). `run`: the emulator's run folder, where the unit's pictures lie in `dim/`.
/// Done: what plays (template 3, while the background mode is 1), the turn-by-turn area beside the map (templates
/// 11 and 12), and a notification of the simple-text template (21). Not done: the other templates, the app menu
/// in the right dial, the hit list, the four-second pop-ups and every transition.
pub fn board(
    car: &Car,
    b: &crate::board::Board,
    run: &std::path::Path,
    v: &mut Values,
    shown: &mut HashSet<String>,
) {
    use crate::board::Board;
    let n = "Scene_Notification";
    let picture = |items: &[crate::board::Item], id: u32, most: (u32, u32)| {
        items
            .iter()
            .find(|i| i.id == id)
            .and_then(|i| unit_picture(run, &i.picture, most))
    };
    if !(3..=8).contains(&car.display_mode) {
        return;
    }
    // a notification that shows hides what plays meanwhile (read)
    let noted = b.notes.last().is_some_and(|n| n.template == 21);
    // --- what plays: template 3, shown for good while the background mode is "now playing" ---
    if car.background == 1 && !noted {
        let s = "Scene2D_Template3_NowPlaying";
        shown.insert(s.into());
        let t = |id: u32| Board::text(&b.sound, id);
        for id in 1..=4 {
            v.text(s, &format!("TextEffectWidget2D_Text{id}"), t(id));
        }
        let cover = picture(&b.sound, 5, (100, 100));
        v.text(
            s,
            "ImageEffectWidget2D_Image",
            cover.as_deref().unwrap_or(""),
        );
        v.on(s, "TelltaleWidget2D_Image", cover.is_some());
        let any = (1..=4).any(|id| !t(id).is_empty()) || cover.is_some();
        v.on(s, "TelltaleWidget2D_Template3", any);
        // where the texts and the two plates stand, by what there is (the pairing of the cases is inferred)
        // an empty second or third line leaves the column, and the lines below move up
        for (id, node) in [(2, "_Note_Header9_Text2"), (3, "_Note_Header9_Text3")] {
            v.nodes.push((
                s.into(),
                node.into(),
                crate::widgets::Set::Pooled(t(id).is_empty()),
            ));
        }
        let lines = [2, 3].iter().filter(|id| !t(**id).is_empty()).count();
        let (text, top, bottom) = match (cover.is_some(), lines) {
            (true, 2) => (161.07, 155.0, 400.0),
            (true, 1) => (176.07, 170.0, 381.0),
            (true, _) => (191.0, 185.0, 362.0),
            (false, 2) => (216.07, 209.0, 358.0),
            (false, 1) => (236.0, 230.5, 347.0),
            (false, _) => (256.0, 250.5, 330.0),
        };
        v.at(s, "TransformationWidget2D_Text", 586.42, text);
        v.at(s, "TransformationWidget2D_Top", 391.0, top);
        v.at(s, "TransformationWidget2D_Bottom", 386.0, bottom);
        v.on(n, "TelltaleWidget2D_NowPlaying", true);
    }
    // --- the map: the video area, and the turn-by-turn texts under it ---
    if car.background == 2 {
        shown.extend([
            "Scene2D_VideoArea_BG".to_string(),
            "Scene2D_VideoArea".to_string(),
        ]);
        let t = |id: u32| Board::text(&b.turn, id);
        // the unit's activation decides: 1 or 2 a route (template 11), 0 none (12). OURS for a state file of an
        // older run, which lacks it: a turn arrow among the items is taken for a set route
        let arrow = picture(&b.turn, 4, (112, 112));
        if b.turn_on.map_or(arrow.is_some(), |on| on != 0) {
            let arrow = arrow.unwrap_or_default();
            let s = "Scene2D_Template11_NavRteSet";
            shown.insert(s.into());
            let main = format!("{} {}", t(2), t(3));
            for (w, text) in [
                ("Header_Template11_1NavRteSet", t(1)),
                ("Note_Template11_2NavRteSet", t(1)),
                ("Note_Template11_3NavRteSet", t(1)),
                ("MainText_Template11_1NavRteSet", main.trim()),
                ("MainText_Template11_2NavRteSet", main.trim()),
                ("MainText_Template11_3NavRteSet", main.trim()),
            ] {
                v.text(s, &format!("TextEffectWidget2D_{w}"), text);
            }
            v.text(
                s,
                "ImageEffectWidget2D_IconTBT_Template11_1NavRteSet",
                &arrow,
            );
            v.text(
                s,
                "ImageEffectWidget2D_IconLane_Template11_1NavRteSet",
                picture(&b.turn, 5, (417, 48)).as_deref().unwrap_or(""),
            );
            // 0 the full line; 2 the small raised one, while a notification shows low beside the map (the ledger
            // marks its reading of which templates do this as inferred)
            v.set(
                s,
                "SwitcherWidget2D_Template11",
                if noted { 2.0 } else { 0.0 },
            );
            v.on(n, "TelltaleWidget2D_NavRouteSet", true);
        } else if b
            .turn
            .iter()
            .any(|i| !i.text.is_empty() || !i.picture.is_empty())
        {
            let s = "Scene2D_Template12_NavRteNotSet";
            shown.insert(s.into());
            v.text(s, "TextEffectWidget2D_Header_Template12_NavRteNotSet", t(1));
            v.text(
                s,
                "TextEffectWidget2D_MainText_Template12_NavRteNotSet",
                t(2),
            );
            v.text(
                s,
                "ImageEffectWidget2D_LaneGuid_Template12_NavRteNotSet",
                picture(&b.turn, 3, (417, 48)).as_deref().unwrap_or(""),
            );
            v.on(s, "TelltaleWidget2D_Template12", true);
            v.on(n, "TelltaleWidget2D_NavRouteSet", true);
        }
    }
    // --- a notification: the newest; only the simple-text template is filled ---
    if let Some(note) = b.notes.last() {
        if note.template == 21 {
            let s = "Scene2D_Template21_SimpleText";
            shown.insert(s.into());
            let ext = car.background == 2;
            let item = Board::text(&note.items, 1);
            for (w, text) in [("Title", note.title.as_str()), ("Item1", item)] {
                v.text(
                    s,
                    &format!("TextEffectWidget2D_{w}"),
                    if ext { "" } else { text },
                );
                v.text(
                    s,
                    &format!("TextEffectWidget2D_{w}_ExtMode"),
                    if ext { text } else { "" },
                );
            }
            v.set(
                s,
                "SwitcherWidget2D_SimpleTextTemplate",
                if ext { 1.0 } else { 0.0 },
            );
            v.on(n, "TelltaleWidget2D_ExternalNotifications", true);
            // The frame when its opening has ended (read; the opening itself, 400 ms closed and 300 ms, is not
            // played). In the middle: plates at their stored places (template 21: a 110, b -38, so both groups
            // end at 0), the content's buffer 115 above the top, the black cover faded out. Beside the map
            // ("low"): no plates, the buffer at its stored place.
            use crate::widgets::Set;
            let mask = "Scene_ExternalNotificationMask";
            for (scene, node, set) in [
                (n, "Top", Set::Y(0.0)),
                (n, "Bottom", Set::Y(0.0)),
                (mask, "Group_offset", Set::Y(if ext { -191.0 } else { 0.0 })),
                (
                    n,
                    "RenderTarget_ExternalNotifications",
                    Set::Y(if ext { 76.0 } else { -115.0 }),
                ),
                (n, "BitmapNode_FadeMask", Set::Alpha(0.0)),
                (n, "BitmapNode_FadeMask", Set::Enabled(!ext)),
            ] {
                v.nodes.push((scene.into(), node.into(), set));
            }
            v.on(n, "Marker_Top_Bar", !ext);
            v.on(n, "Marker_Bottom_Bar", !ext);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_gear_and_the_lines_under_the_dials() {
        let car = Car {
            gear: 4,
            odometer: Some(48213),
            trip: Some(12.34),
            range: Some(540),
            ..Car::default()
        };
        let v = values(&car);
        let b = "Scene_RightDialCenterBottom";
        assert_eq!(v.texts[&format!("{b}/TextEffectWidget2D_GearD")], "D");
        assert_eq!(
            v.texts[&format!("{b}/TextEffectWidget2D_GearD.TextColor")],
            "1,1,1,1"
        );
        assert_eq!(
            v.numbers[&format!("{b}/TransformationWidget2D_PositionD.Position.y")],
            292.0
        );
        assert_eq!(
            v.numbers[&format!("{b}/TransformationWidget2D_ScaleP.Scale.x")],
            0.565
        );
        assert_eq!(
            v.numbers[&format!("{b}/SwitcherWidget2D_GearSelection")],
            1.0
        );
        assert_eq!(v.texts[&format!("{b}/TextEffectWidget2D_DteValue")], "540");
        let l = "Scene_LeftDialCruiseControlSweep";
        assert_eq!(
            v.texts[&format!("{l}/TextEffectWidget2D_TripValue")],
            "12.3"
        );
        assert_eq!(v.numbers[&format!("{l}/SwitcherWidget2D_OdoPostion")], 1.0);
        // nothing named: no letters, no trip line, the range off, a gearbox of type 2 is an automatic too
        let v = values(&Car {
            gearbox: 2,
            ..Car::default()
        });
        assert_eq!(v.texts[&format!("{b}/TextEffectWidget2D_GearP")], "");
        assert_eq!(
            v.numbers[&format!("{b}/SwitcherWidget2D_GearSelection")],
            1.0
        );
        assert_eq!(v.numbers[&format!("{b}/TelltaleWidget2D_DTE")], 0.0);
        assert_eq!(v.numbers[&format!("{l}/TelltaleWidget2D_TripMeter")], 0.0);
    }
    #[test]
    fn the_units_screens_go_into_the_templates() {
        use crate::board::{Board, Item, Screen};
        let item = |id: u32, t: &str| Item {
            id,
            kind: 1,
            text: t.into(),
            ..Default::default()
        };
        let b = Board {
            sound: vec![item(1, "FM"), item(4, "87.5")],
            turn: vec![item(1, "Here")],
            notes: vec![Screen {
                template: 21,
                title: "T".into(),
                items: vec![item(1, "x")],
                ..Default::default()
            }],
            ..Default::default()
        };
        let run = std::path::Path::new("/nonexistent");
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        board(
            &Car {
                background: 1,
                ..Car::default()
            },
            &b,
            run,
            &mut v,
            &mut shown,
        );
        // a notification hides what plays meanwhile
        assert!(
            !shown.contains("Scene2D_Template3_NowPlaying")
                && shown.contains("Scene2D_Template21_SimpleText")
                && !shown.contains("Scene2D_VideoArea")
        );
        let (mut v2, mut shown2) = (Values::default(), HashSet::new());
        board(
            &Car {
                background: 1,
                ..Car::default()
            },
            &Board {
                notes: vec![],
                ..b.clone()
            },
            run,
            &mut v2,
            &mut shown2,
        );
        assert!(shown2.contains("Scene2D_Template3_NowPlaying"));
        assert_eq!(
            v2.texts["Scene2D_Template3_NowPlaying/TextEffectWidget2D_Text4"],
            "87.5"
        );
        assert_eq!(
            v2.numbers["Scene2D_Template3_NowPlaying/TransformationWidget2D_Text.Position.y"],
            256.0
        );
        assert_eq!(
            v.texts["Scene2D_Template21_SimpleText/TextEffectWidget2D_Item1"],
            "x"
        );
        // beside the map: the route line, and the notification in its low form
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        board(
            &Car {
                background: 2,
                ..Car::default()
            },
            &b,
            run,
            &mut v,
            &mut shown,
        );
        assert!(
            shown.contains("Scene2D_Template12_NavRteNotSet")
                && shown.contains("Scene2D_VideoArea")
                && !shown.contains("Scene2D_Template3_NowPlaying")
        );
        assert_eq!(
            v.texts["Scene2D_Template21_SimpleText/TextEffectWidget2D_Item1_ExtMode"],
            "x"
        );
        // with the dials off nothing of it shows
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        board(
            &Car {
                background: 1,
                display_mode: 9,
                ..Car::default()
            },
            &b,
            run,
            &mut v,
            &mut shown,
        );
        assert!(shown.is_empty());
    }
    #[test]
    fn the_app_menu() {
        use crate::board::{Board, Item, Screen};
        let row = |g: u32, t: &str| Item {
            id: g + 10,
            group: g,
            kind: 1,
            text: t.into(),
            ..Default::default()
        };
        let media = Screen {
            app: 3,
            id: 7,
            template: 1,
            title: "Media".into(),
            items: (1..=6).map(|g| row(g, "x")).collect(),
        };
        let b = Board {
            apps: vec![
                media,
                Screen {
                    app: 4,
                    id: 8,
                    title: "Phone".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        // steps: no wrap, the list follows with one row of look-ahead, another tab starts at its top
        let mut m = Menu {
            tab: 1,
            ..Menu::default()
        };
        m.step(&b, 0, -1);
        assert_eq!(
            m,
            Menu {
                tab: 1,
                row: 0,
                top: 0
            }
        );
        for _ in 0..4 {
            m.step(&b, 0, 1);
        }
        assert_eq!((m.row, m.top), (4, 2));
        m.step(&b, 0, 5);
        assert_eq!((m.row, m.top), (5, 2));
        // the display names the row by its group, with the screen's id and app
        assert_eq!(m.chosen(&b), Some((7, 3, 6)));
        m.step(&b, 0, -3);
        assert_eq!((m.row, m.top), (2, 1));
        let run = std::path::Path::new("/nonexistent");
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        menu(&Car::default(), &b, run, &m, &mut v, &mut shown);
        let s = "Scene_AppsNormal";
        assert!(shown.contains(s));
        assert_eq!(
            v.texts[&format!("{s}/Composite_TitleElement1/TextEffectWidget2D_Header")],
            "Media"
        );
        assert_eq!(
            v.numbers[&format!("{s}/CustomListWidget2D_AppTitle.Count")],
            3.0
        );
        // the row elements hold the rows from the first in view on (here the second)
        assert_eq!(
            v.numbers[&format!("{s}/CustomListWidget2D_AppList.Count")],
            5.0
        );
        assert_eq!(
            v.numbers[&format!("{s}/CustomListWidget2D_AppList.Focus")],
            1.0
        );
        assert_eq!(v.numbers[&format!("{s}/TelltaleWidget2D_Scrollbar")], 1.0);
        assert_eq!(v.numbers[&format!("{s}/SwitcherWidget2D_ListArea")], 0.0);
        // a screen without items waits; a notification closes the menu
        m.step(&b, 1, 0);
        assert_eq!(
            (m, m.chosen(&b)),
            (
                Menu {
                    tab: 2,
                    row: 0,
                    top: 0
                },
                None
            )
        );
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        menu(&Car::default(), &b, run, &m, &mut v, &mut shown);
        assert_eq!(v.numbers[&format!("{s}/SwitcherWidget2D_ListArea")], 2.0);
        let noted = Board {
            notes: vec![Screen::default()],
            ..b.clone()
        };
        let (mut v, mut shown) = (Values::default(), HashSet::new());
        menu(&Car::default(), &noted, run, &m, &mut v, &mut shown);
        assert!(shown.is_empty());
    }
    #[test]
    fn the_speed_scale_bends_at_200() {
        assert_eq!(speed_value(0.0, false), 0.0);
        assert_eq!(speed_value(120.0, false), 120.0);
        assert_eq!(speed_value(200.0, false), 200.0);
        assert!((speed_value(260.0, false) - 240.2).abs() < 0.3);
        assert_eq!(speed_value(400.0, false), 240.0);
        assert_eq!(speed_value(200.0, true), 160.0);
    }
    #[test]
    fn the_right_dial_follows_the_driver_display() {
        let has = |dd: u8, s: &str| {
            scenes(&Car {
                driver_display: dd,
                ..Car::default()
            })
            .contains(s)
        };
        assert!(has(0, "Scene_RightDialRPM") && !has(0, "Scene_BatteryGauge"));
        assert!(has(1, "Scene_RightDialEcoGuide"));
        assert!(has(5, "Scene_RightDialRPMHybrid") && has(5, "Scene_BatteryGauge"));
        assert!(
            has(7, "Scene_RightDialHybrid")
                && has(7, "Scene_BatteryGauge")
                && !has(7, "Scene_RightDialRPM")
        );
        assert!(!has(10, "Scene_RightDialRPM") && has(10, "Scene_RightDial"));
        let off = scenes(&Car {
            display_mode: 9,
            ..Car::default()
        });
        assert!(off.contains("Scene_Notification") && !off.contains("Scene_LeftDial"));
        assert!(scenes(&Car {
            display_mode: 0,
            ..Car::default()
        })
        .contains("Scene_Startup"));
    }
    #[test]
    fn a_hybrids_rev_scale_is_in_pieces() {
        assert_eq!(hybrid_rpm_value(2000.0), 1595.0);
        assert_eq!(hybrid_rpm_value(4000.0), 3725.0);
        assert_eq!(hybrid_rpm_value(6000.0), 5863.0);
    }
}
