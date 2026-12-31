// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// `--check`: a fake `openp2000-dsp` and the equalizer files in the output
/// directory, so that the Equalizer page exists and its effects can be read
/// back. Sending starts switched off (no enable file), as in the image.
pub(crate) fn dsp_eq_test_files(output: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = output.join("dsp-eq-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let tool = dir.join("openp2000-dsp");
    std::fs::write(
        &tool,
        "#!/bin/sh\nf=; echo \"$@\" >> \"$0.calls\"\nwhile [ $# -gt 0 ]; do [ \"$1\" = --file ] && f=$2; shift; done\n[ -z \"$f\" ] || grep '^EQ ' \"$f\" >> \"$0.calls\"\n",
    )?;
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755))?;
    // SAFETY: before any other thread exists (called from main, before the UI is built).
    unsafe {
        std::env::set_var("OPENP2000_DSP_TOOL", &tool);
        std::env::set_var("OPENP2000_DSP_FILE", dir.join("state/dsp-eq.conf"));
        std::env::set_var("OPENP2000_DSP_ENABLE", dir.join("dsp-eq.enable"));
        std::env::set_var(overall_volume::FILE_ENV, dir.join("state/volume.conf"));
        std::env::set_var(mic_boost::FILE_ENV, dir.join("state/mic-boost.conf"));
        std::env::set_var("OPENP2000_DSP_DEBOUNCE_MS", "100");
    }
    Ok(())
}

/// Settings > Audio > Overall volume, from the Audio page and back to its Back:
/// 30 without a file; one step a detent and by touch; saved; sent once, and
/// only with sending enabled.
pub(crate) fn volume_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    dir: &Path,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let s = ui.global::<SettingsState>();
    let calls = dir.join("openp2000-dsp.calls");
    let enable = dir.join("dsp-eq.enable");
    let text = || ui.global::<SettingsState>().get_level_text().to_string();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let row = c.borrow().rows.iter().position(|r| r.label == "Overall volume").ok_or("no Overall volume row")?;
    assert_eq!(c.borrow().rows[row].value, "30", "the MCU's factory value without a file");
    down_enter(ui, 1 + row)?;
    assert_eq!((s.get_kind(), title(), text()), (ScreenKind::Slider, "Overall volume".into(), "30".into()));
    assert!(!overall_volume::file_path().exists() && !calls.exists(), "nothing written or sent before a change");
    // The knob: one step a detent, over the whole range, clamped at both ends.
    tap(ui, "Down")?;
    tap(ui, "Enter")?;
    assert!(ui.global::<Focus>().get_editing(), "a push on the slider starts adjusting it");
    for want in [31, 32, 32] {
        tap(ui, "Right")?;
        assert_eq!(text(), want.to_string());
    }
    for want in (0..32).rev().chain([0]) {
        tap(ui, "Left")?;
        assert_eq!(text(), want.to_string());
    }
    assert_eq!(title(), "Overall volume - not sent: sending is off");
    std::thread::sleep(Duration::from_millis(300));
    assert!(!calls.exists(), "the tool is not run while sending is off");
    // Sending enabled, a finger: only the last of the levels it passes is sent.
    std::fs::write(&enable, "")?;
    for level in [0.2, 0.4, 0.5] {
        s.invoke_level_moved(level);
    }
    s.invoke_level_done(0.625);
    assert_eq!(text(), "20");
    assert_eq!(overall_volume::current(), 20);
    assert!(overall_volume::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Overall volume");
    assert_eq!(std::fs::read_to_string(&calls)?.lines().next(), Some("--volume 20 --send"));
    assert_eq!(std::fs::read_to_string(&calls)?.matches("--volume").count(), 1, "exactly one call");
    capture("overall-volume")?;
    // As it was, for the Equalizer's checks.
    std::fs::remove_file(&enable)?;
    std::fs::remove_file(&calls)?;
    // The knob alone leaves the page: a push ends adjusting, a push on Back goes back.
    let f = ui.global::<Focus>();
    if f.get_editing() {
        tap(ui, "Enter")?;
    }
    assert!(!f.get_editing(), "a second push ends adjusting");
    tap(ui, "Up")?;
    assert_eq!((f.get_main_index(), f.get_editing(), text()), (0, false, "20".into()), "on Back, the level untouched");
    tap(ui, "Enter")?;
    assert_eq!((title(), f.get_editing()), ("Audio".into(), false), "a push on Back leaves the page");
    assert_eq!(c.borrow().rows[row].value, "20");
    for _ in 0..=row + 1 {
        tap(ui, "Up")?;
    }
    assert_eq!(ui.global::<Focus>().get_main_index(), 0);
    mic_boost_checks(ui, c, capture)
}

/// Settings > Audio > Call microphone boost, from the Audio page and back to its
/// Back: Normal without a file; a choice is written for the next call.
pub(crate) fn mic_boost_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let f = ui.global::<Focus>();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let file = mic_boost::file_path();
    let row = c.borrow().rows.iter().position(|r| r.label == "Call microphone boost").ok_or("no Call microphone boost row")?;
    assert_eq!(c.borrow().rows[row].value, "Normal (+12 dB)", "the image's gain without a file");
    capture("audio-microphone-boost")?;
    for (at, label, db) in [(2, "High (+18 dB)", 18), (3, "Maximum (+24 dB)", 24), (0, "Low (+6 dB)", 6), (1, "Normal (+12 dB)", 12)] {
        down_enter(ui, 1 + row)?;
        assert_eq!(title(), "Call microphone boost (next call)");
        if db == 18 {
            assert!(!file.exists(), "nothing written before a choice");
        }
        if db == 24 {
            capture("microphone-boost")?;
        }
        down_enter(ui, 1 + at)?; // choice 0 is the first stop after Back
        assert!(std::fs::read_to_string(&file)?.ends_with(&format!("\nMIC_BOOST_DB={db}\n")), "{label}");
        c.borrow_mut().redraw_settings(ui);
        assert_eq!(title(), "Audio", "a choice goes back");
        assert_eq!(c.borrow().rows[row].value, label);
        for _ in 0..=row + 1 {
            tap(ui, "Up")?;
        }
        assert_eq!(f.get_main_index(), 0);
    }
    Ok(())
}

/// Settings > Audio > Equalizer, the graph: flat; a preset (Bass) with sending
/// off (saved, nothing sent, the title says so); a band adjusted with the knob
/// (push, turn, push) and clamped at +12 dB; a band set by touch; then with
/// sending enabled the reset sends once, gains only; then a failing tool is
/// shown. Screens: dsp-eq*.png.
pub(crate) fn dsp_eq_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let tool = std::env::var_os("OPENP2000_DSP_TOOL").map(PathBuf::from).ok_or("no equalizer test files")?;
    let dir = tool.parent().map(Path::to_path_buf).ok_or("no equalizer test dir")?;
    let file = dir.join("state/dsp-eq.conf");
    let calls = || std::fs::read_to_string(dir.join("openp2000-dsp.calls")).unwrap_or_default();
    let saved = || std::fs::read_to_string(&file).unwrap_or_default();
    let index_of = |label: &str| c.borrow().rows.iter().position(|r| r.label == label);
    let s = ui.global::<SettingsState>();
    let f = ui.global::<Focus>();
    let title = || ui.global::<SettingsState>().get_title().to_string();
    let gains = || ui.global::<SettingsState>().get_eq_gains().iter().collect::<Vec<i32>>();
    let text = |band: usize| ui.global::<SettingsState>().get_eq_texts().row_data(band).unwrap_or_default().to_string();
    let preset = || ui.global::<SettingsState>().get_eq_preset().to_string();
    let keys = |ui: &AppWindow, key: &str, n: usize| -> Result<(), String> {
        for _ in 0..n {
            tap(ui, key)?;
        }
        Ok(())
    };
    let band_stop = |b: usize| dsp_eq::stop_index(dsp_eq::Stop::Band(b)) as i32;
    // root -> Audio -> Equalizer
    for _ in 0..=index_of("Audio").ok_or("no Audio row")? {
        tap(ui, "Down")?;
    }
    assert_eq!(gains(), vec![18; 16], "preview reads all saved bands");
    assert_eq!(preset(), "Flat");
    capture("settings-audio-preview")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Audio");
    volume_checks(ui, c, &dir, capture)?;
    down_enter(ui, 1 + index_of("Equalizer").ok_or("no Equalizer row (the tool is there)")?)?;
    assert_eq!(title(), "Equalizer");
    assert_eq!(s.get_kind(), ScreenKind::Equalizer, "drawn as the graph");
    assert_eq!(gains(), vec![18; 16]);
    assert_eq!(preset(), "Flat");
    assert_eq!(s.get_eq_labels().row_count(), 16);
    assert_eq!(s.get_eq_curve().as_str(), dsp_eq::curve(&[dsp_eq::FLAT_GAIN; dsp_eq::BANDS]));
    assert_eq!(c.borrow().target_count(ui), dsp_eq::STOPS as i32, "Back, Preset, Reset, 16 bands");
    assert!(!file.exists() && calls().is_empty(), "nothing written or sent before a change");
    assert_eq!(f.get_main_index(), 0, "on Back, as every page starts");
    capture("dsp-eq-flat")?;
    // Preset > Bass, with sending off: saved, not sent; back on the Preset stop
    tap(ui, "Right")?;
    assert_eq!(f.get_main_index(), 1);
    tap(ui, "Enter")?;
    assert_eq!(title(), "Preset");
    let curves = s.get_preset_curves();
    assert_eq!(curves.row_count(), dsp_eq::PRESETS.len() + 1);
    assert_eq!(curves.row_data(dsp_eq::PRESETS.len()).unwrap(), s.get_eq_curve());
    for (i, (id, _, _)) in dsp_eq::PRESETS.iter().enumerate() {
        assert_eq!(curves.row_data(i).unwrap().as_str(), dsp_eq::curve(&dsp_eq::preset_gains(id).unwrap()));
    }
    capture("dsp-eq-presets")?;
    down_enter(ui, 2)?; // Back, Flat, Bass
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(s.get_kind(), ScreenKind::Equalizer);
    assert_eq!(title(), "Equalizer - preview, sending is off");
    assert_eq!(f.get_main_index(), 1, "the focus returns to Preset");
    assert_eq!(preset(), "Bass");
    assert_eq!(gains()[..6], [25, 25, 23, 21, 19, 18]);
    assert_eq!(text(1), "+4.7 dB");
    assert!(saved().contains("preset=bass\nEQ 31,81,25 63,81,25 80,81,23 "));
    std::thread::sleep(Duration::from_millis(400));
    assert!(calls().is_empty(), "the tool is not run while sending is off");
    capture("dsp-eq-bass-preview")?;
    // 63 Hz with the knob: turn to it, push, turn clockwise twice and back once, push
    keys(ui, "Right", 3)?;
    assert_eq!((f.get_main_index(), f.get_editing()), (band_stop(1), false));
    capture("dsp-eq-band-selected")?;
    tap(ui, "Enter")?;
    assert!(f.get_editing(), "a push on a band starts adjusting it");
    keys(ui, "Right", 2)?;
    tap(ui, "Left")?;
    assert_eq!(f.get_main_index(), band_stop(1), "turning adjusts, it does not move");
    assert_eq!(gains()[1], 26);
    assert_eq!(text(1), "+5.3 dB");
    assert_eq!(preset(), "Custom");
    assert!(saved().contains("preset=custom\nEQ 31,81,25 63,81,26 "), "one step more");
    capture("dsp-eq-adjust")?;
    tap(ui, "Enter")?;
    assert!(!f.get_editing(), "a second push ends adjusting");
    // 31 Hz: up to the clamp at +12 dB; Back ends adjusting, not the page
    tap(ui, "Left")?;
    tap(ui, "Enter")?;
    keys(ui, "Up", 15)?;
    assert_eq!(gains()[0], 36, "clamped at +12 dB");
    assert!(saved().contains("EQ 31,81,36 63,81,26 "));
    assert_eq!(text(0), "+12 dB");
    tap(ui, "Escape")?;
    assert_eq!((f.get_editing(), title().starts_with("Equalizer")), (false, true));
    tap(ui, "Enter")?;
    keys(ui, "Down", 27)?;
    tap(ui, "Enter")?;
    assert_eq!(gains()[0], 9, "-6 dB");
    // touch: a band touched is selected; dragged, it takes the value drawn there
    s.invoke_eq_band(5);
    assert_eq!((f.get_main_index(), f.get_editing()), (band_stop(5), false));
    s.invoke_eq_drag(5, dsp_eq::gain_y(30) as f32);
    assert_eq!(gains()[5], 30);
    assert!(saved().contains(" 600,81,30 "));
    let before = std::fs::metadata(&file)?.modified()?;
    s.invoke_eq_drag(5, dsp_eq::gain_y(30) as f32 + 0.001);
    assert_eq!(std::fs::metadata(&file)?.modified()?, before, "the same value is not written again");
    assert_eq!(title(), "Equalizer - preview, sending is off");
    capture("dsp-eq-touch")?;
    // Sending enabled: Reset to flat (by touch) is sent once, gains only
    std::fs::write(dir.join("dsp-eq.enable"), "")?;
    s.invoke_eq_open(dsp_eq::RESET_CHILD as i32);
    assert_eq!(title(), "Reset to flat");
    down_enter(ui, 1)?;
    assert_eq!(f.get_main_index(), 2, "the focus returns to Reset");
    assert!(dsp_eq::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Equalizer - sent");
    assert_eq!(preset(), "Flat");
    assert_eq!(gains(), vec![18; 16]);
    assert!(saved().contains("preset=flat\nEQ 31,81,18 63,81,18 "));
    let sent = calls();
    assert!(sent.starts_with(&format!("--send --only gains --file {}\nEQ 31,81,18 ", file.display())), "{sent}");
    assert_eq!(sent.lines().count(), 2, "exactly one call");
    capture("dsp-eq-sent")?;
    // a refusing tool is shown, the choice stays saved (Preset > Treble by knob)
    std::fs::write(&tool, "#!/bin/sh\nexit 8\n")?;
    tap(ui, "Left")?;
    tap(ui, "Enter")?;
    assert_eq!(title(), "Preset");
    down_enter(ui, 3)?; // Back, Flat, Bass, Treble
    assert!(dsp_eq::wait_idle(Duration::from_secs(10)));
    c.borrow_mut().redraw_settings(ui);
    assert_eq!(title(), "Equalizer - not sent: sending is off");
    assert_eq!(preset(), "Treble");
    capture("dsp-eq-error")?;
    // leave: Back to Audio, then to the root
    tap(ui, "Escape")?;
    assert_eq!(title(), "Audio");
    tap(ui, "Escape")?;
    assert!(c.borrow().route.is_empty());
    keys(ui, "Up", 12)?;
    Ok(())
}
