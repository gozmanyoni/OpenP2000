// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

fn ui() -> AppWindow {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(PhysicalSize::new(1280, 480));
    ui.show().unwrap();
    ui
}

/// A phone's session that waits for its picture, as the loop sees it.
fn waiting_phone() -> (core_link::Phone, core_link::Seen) {
    let before = core_link::Seen { front: Some(livi_core_proto::state::Front::Livi), streaming: false };
    let now = core_link::Seen { streaming: true, ..before };
    let mut phone = core_link::Phone::default();
    phone.follow(before, now);
    assert!(phone.pending());
    (phone, now)
}

#[test]
fn the_hosts_picture_flips_the_page_without_any_other_work_of_the_pass() {
    if picture_mark::uptime_ms().is_none() {
        return; // no boot clock on this machine
    }
    let ui = ui();
    let controller = RefCell::new(Controller::new());
    let dir = std::env::temp_dir().join(format!("ui-flip-first-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mark = dir.join(picture_mark::FILE);
    let (mut phone, seen) = waiting_phone();
    let mut wait = picture_mark::Wait::default();
    let mut connecting = connecting::Connecting::default();
    ui.set_page(Page::Home);
    // No mark yet: nothing flips (this call also starts the wait).
    assert!(!picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
    assert_eq!(ui.get_page(), Page::Home);
    // The host writes its mark: the very next call flips, whatever else a pass has to do.
    std::fs::write(&mark, "999999999999\n").unwrap();
    assert!(picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
    assert_eq!(ui.get_page(), Page::Projection);
    assert_eq!(ui.get_phone(), PhoneState::Streaming);
    // Once flipped it does not flip again.
    assert!(!picture_mark_flip(&ui, &controller, Some(&mark), &mut wait, &mut phone, seen, &mut connecting));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_state_change_asks_for_the_cover_and_the_loop_thread_never_decodes_it() {
    let ui = ui();
    let mut c = Controller::new();
    c.artwork.start_worker(|| {});
    let cover = artwork::sample(900, 900, image::ImageFormat::Jpeg);
    let state = json!({"nowPlaying": {"title": "Song", "artist": "Band", "album": "Album", "playing": true, "artwork": cover}, "devices": []});
    // The phone's page is in front: the state is followed, the cover is kept back.
    ui.set_page(Page::Projection);
    c.detail = frame_log::Detail::default();
    c.follow(&ui, Some(&state));
    assert!(!ui.get_has_artwork());
    assert_eq!(ui.get_track_title().as_str(), "Song", "the text is followed at once");
    assert!(c.artwork.busy());
    for _ in 0..20 {
        c.art_step(&ui);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!ui.get_has_artwork(), "not decoded while the cover cannot be seen");
    // A session that waits for its picture holds it back on the home page too.
    ui.set_page(Page::Home);
    c.art_hold = true;
    for _ in 0..20 {
        c.art_step(&ui);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!ui.get_has_artwork());
    // The page that shows it: decoded on the thread, shown by a later step.
    c.art_hold = false;
    for _ in 0..600 {
        c.art_step(&ui);
        if ui.get_has_artwork() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(ui.get_has_artwork());
    assert_eq!(ui.get_artwork().size().width, artwork::MAX_PX);
    assert!(c.detail.cover_worker_ms.is_some(), "the pass detail names the decode");
}
