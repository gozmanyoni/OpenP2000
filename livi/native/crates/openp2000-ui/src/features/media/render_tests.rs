// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the Media pages cost to draw, and what they leave to the video layer.

use livi_core_proto::state::State;
use serde_json::json;
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};

use crate::{
    AppWindow, Controller, Focus, FramebufferPlatform, MediaMenu, Page, PhysicalSize, advance, key_text, media_checks,
    visible,
};

const W: usize = 1280;
const H: usize = 480;

fn window() -> (std::rc::Rc<MinimalSoftwareWindow>, AppWindow) {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(PhysicalSize::new(W as u32, H as u32));
    ui.show().unwrap();
    (window, ui)
}

/// One frame as the unit draws it: the pixels drawn, 0 when nothing was.
fn frame(window: &MinimalSoftwareWindow, pixels: &mut [PremultipliedRgbaColor]) -> u32 {
    advance(16);
    let mut drawn = 0;
    window.draw_if_needed(|r| {
        drawn = r.render(pixels, W).iter().map(|(_, s)| s.width * s.height).sum();
    });
    drawn
}

fn whole(window: &MinimalSoftwareWindow) -> Vec<PremultipliedRgbaColor> {
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.set_repaint_buffer_type(RepaintBufferType::NewBuffer);
        r.render(&mut pixels, W);
        r.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
    });
    pixels
}

fn key(ui: &AppWindow, c: &mut Controller, name: &str) {
    let text = key_text(name).unwrap();
    c.key(ui, text.as_str(), true);
    c.key(ui, text.as_str(), false);
}

fn feed(ui: &AppWindow, c: &mut Controller, files: serde_json::Value) {
    c.media.fed = State::filled(json!({
        "library": {"volumes": [{"kind": "removable", "name": "ROADTRIP", "path": media_checks::ROOT, "tracks": 0}]},
        "files": files,
    }));
    c.media_changed(ui);
}

#[test]
fn a_knob_step_in_a_folder_of_thousands_repaints_two_rows() {
    let (window, ui) = window();
    let mut c = Controller::new();
    let names: Vec<String> = (0..3000).map(|i| format!("{i:04} Song.mp3")).collect();
    let names: Vec<(&str, bool)> = names.iter().map(|n| (n.as_str(), false)).collect();
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    feed(&ui, &mut c, json!({}));
    c.open_page(&ui, Page::Media);
    frame(&window, &mut pixels);
    c.media_touch(&ui, 2);
    feed(&ui, &mut c, json!({"folder": media_checks::folder(media_checks::ROOT, &names)}));
    assert_eq!(ui.global::<MediaMenu>().get_total(), 3000);
    assert_eq!(slint::Model::row_count(&ui.global::<MediaMenu>().get_rows()), 7, "only what the screen shows");
    assert!(frame(&window, &mut pixels) > 0);
    assert_eq!(frame(&window, &mut pixels), 0, "nothing to draw at rest");
    let two_rows = 2 * W as u32 * 60;
    for at in 2..=6 {
        key(&ui, &mut c, "Right");
        assert_eq!(ui.global::<Focus>().get_main_index(), at);
        let drawn = frame(&window, &mut pixels);
        assert!(drawn > 0 && drawn <= two_rows, "step to {at}: {drawn} px");
        assert_eq!(frame(&window, &mut pixels), 0, "no second frame after the step to {at}");
    }
    // Past the last row the list moves on: the list, never more, and right.
    for _ in 0..20 {
        key(&ui, &mut c, "Right");
        let drawn = frame(&window, &mut pixels);
        assert!(drawn > 0 && drawn <= W as u32 * 6 * 60, "{drawn} px");
    }
    // (As the display gets it: this page has no holes, an undrawn pixel is black.)
    let flat = |p: &[PremultipliedRgbaColor]| p.iter().map(|c| visible(c, false, false)).collect::<Vec<_>>();
    let (shown, right) = (flat(&pixels), flat(&whole(&window)));
    let wrong: Vec<_> = (0..W * H).filter(|i| shown[*i] != right[*i]).map(|i| (i % W, i / W, shown[i], right[i])).collect();
    assert!(wrong.is_empty(), "{} pixels are not the last step's: {:?} .. {:?}", wrong.len(), &wrong[..wrong.len().min(6)], wrong.last());
    // The song's second changes nothing in a folder: no frame.
    let song = |ms: u32| {
        json!({"active": true, "playing": true, "file": "/media/usb/ROADTRIP/0001 Song.mp3", "title": "Song",
            "elapsedMs": ms, "durationMs": 100_000, "folder": media_checks::folder(media_checks::ROOT, &names[..9])})
    };
    feed(&ui, &mut c, song(1000));
    frame(&window, &mut pixels);
    feed(&ui, &mut c, song(2000));
    assert_eq!(frame(&window, &mut pixels), 0, "a second later nothing is drawn");
}

#[test]
fn the_phones_song_has_its_time_and_length() {
    let (window, ui) = window();
    let mut c = Controller::new();
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    let mut say = |c: &mut Controller, ms: u32| {
        c.media.fed = State::filled(json!({"nowPlaying": {"title": "Song", "player": "phone", "playing": false,
            "elapsedMs": ms, "durationMs": 200_000}}));
        c.media_changed(&ui);
        frame(&window, &mut pixels)
    };
    say(&mut c, 50_000);
    assert_eq!(ui.get_total_ms(), 0.0, "the page is closed");
    c.open_page(&ui, Page::Media);
    assert_eq!((ui.get_elapsed_ms(), ui.get_total_ms(), ui.get_progress()), (50_000.0, 200_000.0, 0.25));
    // Until the page has come to rest.
    for _ in 0..40 {
        say(&mut c, 50_000);
    }
    let drawn = say(&mut c, 51_000);
    assert!(drawn > 0 && drawn < W as u32 * 60, "a second draws its line only: {drawn} px");
    assert_eq!(say(&mut c, 51_000), 0, "and nothing without news");
}

#[test]
fn the_film_shows_through_every_pixel_the_controls_leave() {
    let (window, ui) = window();
    let mut c = Controller::new();
    let names = [("Trailer.mp4", false)];
    let folder = media_checks::folder(media_checks::ROOT, &names);
    let film = |ms: u32| {
        json!({"active": true, "playing": true, "video": true, "file": "/media/usb/ROADTRIP/Trailer.mp4",
            "elapsedMs": ms, "durationMs": 90_000, "folder": folder.clone()})
    };
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    feed(&ui, &mut c, json!({"folder": folder.clone()}));
    c.open_page(&ui, Page::Media);
    frame(&window, &mut pixels);
    c.media_touch(&ui, 2);
    c.media_touch(&ui, 1);
    assert_eq!(ui.get_page(), Page::Interaction, "parked?");
    c.media_question_touch(&ui, 1);
    frame(&window, &mut pixels);
    assert!(!c.media_through(&ui));
    assert!(whole(&window).iter().all(|p| p.alpha == 255), "opaque while there is no picture");
    feed(&ui, &mut c, film(1000));
    frame(&window, &mut pixels);
    assert!(c.media_through(&ui));
    // With the controls: whole rows of holes above, a solid bar below.
    let page = whole(&window);
    let bar = page.chunks(W).position(|row| row[0].alpha != 0).expect("the bar");
    assert!((330..370).contains(&bar), "the bar starts at {bar}");
    assert!(page[..bar * W].iter().all(|p| p.alpha == 0), "no pixel over the picture");
    assert!(page[bar * W..].iter().all(|p| p.alpha == 255), "no half-transparent pixel in the bar");
    // Without: nothing at all, and a second of the film draws nothing.
    c.media.menu.hide();
    c.media_changed(&ui);
    frame(&window, &mut pixels);
    assert!(whole(&window).iter().all(|p| p.alpha == 0), "all holes");
    frame(&window, &mut pixels);
    feed(&ui, &mut c, film(2000));
    assert_eq!(frame(&window, &mut pixels), 0, "nothing to draw while the film runs");
}
