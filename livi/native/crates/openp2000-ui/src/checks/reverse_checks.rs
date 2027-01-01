// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// After `reverse_checks`, from the home page: "Automatic on reverse gear"
/// turned off on its settings page (knob) keeps the view down in reverse;
/// turned on again while in reverse (as core's configuration would say), the
/// view comes up. Back Home after. (Without a core, opening Settings again
/// starts from the stand-alone state, so the second change is not made
/// through the page.)
pub(crate) fn reverse_auto_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let keys: &[&str] = if Profile::detect().p2000 {
        &["car", "autoSwitchOnReverse"]
    } else {
        &["general", "tabSettings", "camera", "autoSwitchOnReverse"]
    };
    // Home -> Settings -> ... -> the row, with the knob.
    let flip = |ui: &AppWindow| -> Result<(), Box<dyn std::error::Error>> {
        tap(ui, "Home")?;
        turn_to(ui, HomeTile::Settings)?;
        tap(ui, "Enter")?;
        let stack = c.borrow().settings().find(keys).ok_or("no automatic reverse row")?;
        for &at in &stack {
            // Back is focus stop 0.
            down_enter(ui, at + 1)?;
        }
        // On the P2000 the Car page's title also says how the last MCU setting went.
        let title = ui.global::<SettingsState>().get_title();
        assert!(if keys.len() == 2 { title.starts_with("Car") } else { title == "Reverse Camera" }, "{title}");
        tap(ui, "Home")?;
        Ok(())
    };
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let state = || ui.global::<ReverseState>();
    assert!(reverse_auto(&c.borrow()), "on by default");
    flip(ui)?;
    assert!(!reverse_auto(&c.borrow()), "the push turned it off");
    assert_eq!(c.borrow().state["config"]["autoSwitchOnReverse"], false);
    rev.set_auto(reverse_auto(&c.borrow()));
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":true})).ok_or("signal")?);
    assert!(!apply_reverse(ui, &mut rev), "nothing to draw");
    assert!(!state().get_shown() && !rev.on());
    let off = capture("reverse-auto-off")?;
    assert_eq!(off["frame_fingerprint"], home["frame_fingerprint"], "the home page stays");
    c.borrow_mut().change([Change::Config(json!({"autoSwitchOnReverse": true}))]);
    assert!(reverse_auto(&c.borrow()));
    rev.set_auto(reverse_auto(&c.borrow()));
    assert!(apply_reverse(ui, &mut rev), "on again in reverse: the view comes up");
    assert!(state().get_shown());
    rev.heard(reverse::signal(&json!({"signal":"reverse","on":false})).ok_or("signal")?);
    assert!(apply_reverse(ui, &mut rev));
    assert!(!state().get_shown());
    assert_eq!(capture("reverse-auto-back")?["frame_fingerprint"], home["frame_fingerprint"]);
    Ok(())
}

/// Without parking sensors (PCM 3.0): in reverse, radar lines
/// draw nothing, whatever they carry; the guidelines still follow the wheel.
pub(crate) fn no_sensor_checks(
    ui: &AppWindow,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut rev = reverse::Reverse::new(reverse::Config::default());
    let mut hear = |line: Value| -> bool {
        rev.heard(reverse::signal(&line).expect("a reversing signal"));
        apply_reverse(ui, &mut rev)
    };
    let state = || ui.global::<ReverseState>();
    assert_eq!(state().get_sensors(), car::current().parking_sensors(), "the car's sensors");
    setup_reverse(ui, &reverse::Config::default());
    assert!(!state().get_sensors());
    assert!(hear(json!({"signal":"reverse","on":true})));
    let on = capture("reverse-no-sensors")?;
    assert_ne!(on["frame_fingerprint"], home["frame_fingerprint"], "the view covers the page");
    for d in [[0; 8], [0, 0, 0, 0, 6, 6, 0, 255], [2; 8]] {
        assert!(!hear(json!({"signal":"radar","d":d})), "a radar line draws nothing");
    }
    assert!(state().get_zones().iter().chain(state().get_obstacles().iter()).all(|s| s.path.commands.is_empty()));
    assert_eq!(capture("reverse-no-sensors-radar")?["frame_fingerprint"], on["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":10})));
    assert_ne!(capture("reverse-no-sensors-left")?["frame_fingerprint"], on["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":0})));
    assert!(hear(json!({"signal":"reverse","on":false})));
    assert_eq!(capture("reverse-no-sensors-off")?["frame_fingerprint"], home["frame_fingerprint"]);
    Ok(())
}

/// From the home page: listener lines for reverse, steering and radar. While
/// reverse is off they change nothing; on, the view covers the page, the
/// guidelines follow the steering step, the sensor levels light the zone
/// bands (bytes 0..3 front, 4..7 rear) and rear obstacles are drawn in the
/// camera area only while a rear zone sees one; off again, the page is drawn
/// exactly as before.
pub(crate) fn reverse_checks(
    ui: &AppWindow,
    cfg: reverse::Config,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
    home: &Value,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut rev = reverse::Reverse::new(cfg);
    let mut hear = |line: Value| -> bool {
        let signal = reverse::signal(&line).expect("a reversing signal");
        rev.heard(signal);
        apply_reverse(ui, &mut rev)
    };
    let state = || ui.global::<ReverseState>();
    let levels = || state().get_zones().iter().map(|z| z.level).collect::<Vec<_>>();
    let drawn = || {
        state()
            .get_obstacles()
            .iter()
            .map(|o| !o.path.commands.is_empty())
            .collect::<Vec<_>>()
    };
    assert_eq!(state().get_unlit().row_count(), 2, "front and rear bands");
    assert!(!hear(json!({"signal":"steering","side":0,"step":10})), "off: nothing to draw");
    assert!(!hear(json!({"signal":"radar","d":[0,0,0,0,0,0,0,0]})));
    assert!(!hear(json!({"signal":"steering","side":0,"step":0})));
    assert!(!state().get_shown());

    assert!(hear(json!({"signal":"reverse","on":true})));
    assert!(state().get_shown());
    let straight = capture("reverse-straight")?;
    assert_eq!(straight["reverse"], true);
    assert_ne!(straight["frame_fingerprint"], home["frame_fingerprint"], "the view covers the page");
    assert_eq!(levels(), [0; 8]);
    assert_eq!(drawn(), [false; 4], "no obstacle: nothing over the camera area");
    let red_straight = state().get_red();

    // Rear obstacle close in the middle (bytes 5 and 7: the inner zones).
    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,0,2,0,2]})));
    assert_eq!(levels(), [0, 0, 0, 0, 0, 4, 4, 0]);
    assert_eq!(drawn(), [false, true, true, false]);
    let rear = capture("reverse-rear-close")?;
    assert_ne!(rear["frame_fingerprint"], straight["frame_fingerprint"]);
    assert!(hear(json!({"signal":"steering","side":0,"step":10})));
    assert_ne!(state().get_red(), red_straight, "the step changes the path");
    let left = capture("reverse-left-10-rear-close")?;
    assert_ne!(left["frame_fingerprint"], rear["frame_fingerprint"]);
    assert!(!hear(json!({"signal":"steering","side":0,"step":10})), "a repeat draws nothing");

    // Front values only: the front bands, nothing in the camera area.
    assert!(hear(json!({"signal":"radar","d":[4,3,3,0,0,0,0,0]})));
    assert_eq!(drawn(), [false; 4], "front values draw no obstacle");
    assert_eq!(levels(), [2, 3, 0, 3, 0, 0, 0, 0]);
    assert!(hear(json!({"signal":"steering","side":1,"step":20})));
    assert!(hear(json!({"signal":"radar","d":[4,3,3,0,6,4,0,3]})));
    assert_eq!(levels(), [2, 3, 0, 3, 1, 2, 3, 0]);
    assert_eq!(drawn(), [true, true, true, false]);
    let right = capture("reverse-right-20-front-rear")?;
    assert_ne!(right["frame_fingerprint"], left["frame_fingerprint"]);

    // The patterns seen on the unit.
    assert!(hear(json!({"signal":"steering","side":0,"step":0})));
    assert_eq!(state().get_red(), red_straight);
    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,3,2,3,2]})));
    assert_eq!(levels(), [0, 0, 0, 0, 3, 4, 4, 3]);
    capture("reverse-seen-wall")?;
    assert!(hear(json!({"signal":"radar","d":[5,0,0,0,0,6,0,6]})));
    assert_eq!(levels(), [2, 0, 0, 0, 0, 1, 1, 0]);
    assert_eq!(drawn(), [false, true, true, false]);
    capture("reverse-seen-interleaved")?;

    assert!(hear(json!({"signal":"radar","d":[0,0,0,0,0,0,0,0]})));
    assert_eq!(drawn(), [false; 4]);
    let again = capture("reverse-straight-again")?;
    assert_eq!(again["frame_fingerprint"], straight["frame_fingerprint"], "obstacles and bands gone");

    assert!(hear(json!({"signal":"reverse","on":false})));
    assert!(!state().get_shown());
    let off = capture("reverse-off")?;
    assert_eq!(off["reverse"], false);
    assert_eq!(off["frame_fingerprint"], home["frame_fingerprint"], "the page is back as it was");
    assert!(!hear(json!({"signal":"steering","side":0,"step":3})), "off: nothing to draw");
    Ok(())
}

/// The camera's sizes (Settings > Car > Camera size) with a picture under the
/// UI: beside the parking display, full, and full with the car and its bands on
/// top, where everything else stays a hole for the picture. The guide lines
/// follow the picture's place.
pub(crate) fn camera_view_checks(
    ui: &AppWindow,
    cfg: reverse::Config,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let file = camera_format::file_path();
    let state = ui.global::<ReverseState>();
    let mut seen = Vec::new();
    for (name, conf, picture) in [
        ("beside", "", [0, 0, 848, 480]),
        ("full", "REVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=0\n", [0, 0, 1280, 480]),
        ("over", "REVCAM_OUT=1280,480,0,0\nREVCAM_PANEL=1\n", [0, 0, 1280, 480]),
        ("over-original", "REVCAM_OUT=1280,480,0,0\nREVCAM_FIT=shape\n", [320, 0, 640, 480]),
        ("over-cropped", "REVCAM_OUT=1280,480,0,0\nREVCAM_FIT=crop\n", [0, -240, 1280, 960]),
    ] {
        std::fs::write(&file, conf)?;
        let mut rev = reverse::Reverse::new(cfg);
        state.set_see_through(true);
        place_picture(ui, Some(picture));
        for line in [json!({"signal":"radar","d":[4,3,3,0,6,4,0,3]}), json!({"signal":"reverse","on":true})] {
            rev.heard(reverse::signal(&line).ok_or("signal")?);
        }
        apply_reverse(ui, &mut rev);
        assert_eq!((state.get_wide(), state.get_panel()), (name != "beside", name != "full"));
        seen.push(capture(&format!("camera-view-{name}"))?["frame_fingerprint"].clone());
        rev.heard(reverse::Signal::Reverse(false));
        apply_reverse(ui, &mut rev);
    }
    for (i, a) in seen.iter().enumerate() {
        assert!(!seen[..i].contains(a), "every view is drawn differently");
    }
    // The front camera, after reverse: its picture alone.
    let mut rev = reverse::Reverse::new(cfg);
    std::fs::write(&file, "")?;
    place_picture(ui, Some([0, 0, 848, 480]));
    for line in [json!({"signal":"reverse","on":true}), json!({"signal":"reverse","on":false}), json!({"signal":"othercam","on":true})] {
        rev.heard(reverse::signal(&line).ok_or("signal")?);
        apply_reverse(ui, &mut rev);
    }
    assert!(state.get_shown() && !state.get_radar() && state.get_red().commands.is_empty());
    let front = capture("camera-view-front")?["frame_fingerprint"].clone();
    assert!(!seen.contains(&front));
    rev.heard(reverse::Signal::Reverse(true));
    apply_reverse(ui, &mut rev);
    assert!(state.get_radar() && !state.get_red().commands.is_empty(), "the rear view again");
    for signal in [reverse::Signal::Reverse(false), reverse::Signal::Other(false)] {
        rev.heard(signal);
        apply_reverse(ui, &mut rev);
    }
    assert!(!state.get_shown());
    // The knob's: the front camera while still in reverse, with its name, and without what is
    // drawn on the ground behind the car. The sensor display stays.
    let mut rev = reverse::Reverse::new(cfg);
    let radar = json!({"signal":"radar","d":[4,3,3,0,6,4,0,3]});
    for line in [radar, json!({"signal":"reverse","on":true}), json!({"signal":"camera","shown":1,"own":1,"round":1,"gear":1})] {
        rev.heard(reverse::signal(&line).ok_or("signal")?);
    }
    apply_reverse(ui, &mut rev);
    let rear = capture("camera-view-rear")?["frame_fingerprint"].clone();
    for (own, name) in [(1, "camera-view-front-in-reverse"), (0, "camera-view-front-opened")] {
        rev.heard(reverse::signal(&json!({"signal":"camera","shown":2,"own":own,"round":1,"gear":1})).ok_or("signal")?);
        assert!(apply_reverse(ui, &mut rev));
        assert!(state.get_front() && state.get_red().commands.is_empty() && state.get_radar() == (own == 1));
        assert!(state.get_obstacles().iter().all(|o| o.path.commands.is_empty()));
        assert!(![&rear, &front].contains(&&capture(name)?["frame_fingerprint"]), "{name}");
    }
    rev.heard(reverse::signal(&json!({"signal":"camera","shown":1,"own":1,"round":2,"gear":1})).ok_or("signal")?);
    apply_reverse(ui, &mut rev);
    assert_eq!(capture("camera-view-rear-again")?["frame_fingerprint"], rear);
    rev.heard(reverse::signal(&json!({"signal":"camera","shown":0,"own":0,"round":2,"gear":2})).ok_or("signal")?);
    apply_reverse(ui, &mut rev);
    assert!(!state.get_shown(), "though the MCU still has to say that reverse is over");
    // The knob sets the picture: the bar over it, and the file only once it closes.
    let mut rev = reverse::Reverse::new(cfg);
    place_picture(ui, Some([0, 0, 848, 480]));
    rev.heard(reverse::Signal::Reverse(true));
    std::fs::write(&file, "")?;
    apply_reverse(ui, &mut rev);
    let before = capture("camera-bar-none")?["frame_fingerprint"].clone();
    let (now, kept) = (std::time::Instant::now(), picture::current());
    let mut bar = camera_bar::Bar::default();
    for (key, name) in [("Enter", "brightness"), ("Right", "brighter"), ("Enter", "contrast"), ("Left", "less-contrast")] {
        assert_ne!(bar.key(key, Some(key), true, true, true, now), camera_bar::Heard::Nothing);
        show_camera_bar(ui, &bar);
        assert_ne!(capture(&format!("camera-bar-{name}"))?["frame_fingerprint"], before);
    }
    assert_eq!(picture::current(), kept, "not saved while it is turned");
    bar.close();
    show_camera_bar(ui, &bar);
    assert_eq!(capture("camera-bar-closed")?["frame_fingerprint"], before);
    let saved = std::fs::read_to_string(picture::file_path())?;
    assert!(saved.contains("CAMERA_BRIGHTNESS=5\n") && saved.contains("CAMERA_CONTRAST=-5\n"), "{saved}");
    std::fs::remove_file(picture::file_path())?;
    rev.heard(reverse::Signal::Reverse(false));
    apply_reverse(ui, &mut rev);
    std::fs::remove_file(&file)?;
    state.set_see_through(false);
    place_picture(ui, None);
    Ok(())
}
