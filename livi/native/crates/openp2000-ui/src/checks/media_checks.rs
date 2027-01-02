// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

/// The Media page with the knob: the back chevron, previous, play/pause and next are the
/// stops in that order, each push sends the phone's media command (`Controller::media`;
/// without a core counted as not available), the turn stops at both ends, and the
/// chevron goes Home. Touching a button sends the same command.
pub(crate) fn media_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let index = || ui.global::<Focus>().get_main_index();
    assert_eq!(ui.get_page(), Page::Media);
    assert_eq!(c.borrow().target_count(ui), MEDIA_STOPS);
    let start = if ui.global::<Ui>().get_compact() { 2 } else { 0 };
    assert_eq!(index(), start, "the page opens on the back chevron, the small panel's on play");
    for _ in 0..start {
        tap(ui, "Left")?;
    }
    c.borrow_mut().media_sent.clear();
    let mut prints = Vec::new();
    for (i, name) in ["back", "prev", "play", "next"].into_iter().enumerate() {
        assert_eq!(index(), i as i32);
        prints.push(capture(&format!("media-focus-{name}"))?["frame_fingerprint"].clone());
        tap(ui, "Right")?;
    }
    assert_eq!(index(), MEDIA_STOPS - 1, "the turn stops at Next");
    prints.dedup();
    assert_eq!(prints.len(), 4, "each stop is drawn focused: {prints:?}");
    let missed = c.borrow().unavailable_actions;
    for (at, want) in [(1, MediaControl::Prev), (2, MediaControl::PlayPause), (3, MediaControl::Next)] {
        ui.global::<Focus>().set_main_index(at);
        tap(ui, "Enter")?;
        assert_eq!(c.borrow().media_sent.last(), Some(&want), "push on stop {at}");
        assert_eq!(ui.get_page(), Page::Media, "a media button keeps the page");
    }
    assert_eq!(c.borrow().unavailable_actions, missed + 3, "no core here: counted, not lost silently");
    ui.invoke_play_pause();
    ui.invoke_next();
    ui.invoke_prev();
    assert_eq!(
        c.borrow().media_sent,
        [MediaControl::Prev, MediaControl::PlayPause, MediaControl::Next, MediaControl::PlayPause, MediaControl::Next, MediaControl::Prev],
        "knob pushes, then touches"
    );
    for _ in 0..6 {
        tap(ui, "Left")?;
    }
    assert_eq!(index(), 0, "the turn stops at Back");
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Home, "the chevron leads Home");
    turn_to(ui, HomeTile::Media)?;
    tap(ui, "Enter")?;
    assert_eq!(ui.get_page(), Page::Media);
    ui.invoke_media_back();
    assert_eq!(ui.get_page(), Page::Home, "touching the chevron as well");
    ui.global::<Focus>().set_main_index(1);
    tap(ui, "Enter")?;
    tap(ui, "Escape")?;
    assert_eq!(ui.get_page(), Page::Home, "and the Back key");
    Ok(())
}

/// Album artwork: core's `nowPlaying.artwork` reaches the home Media tile and
/// the Media page, goes with its album and is gone when core stops sending it.
pub(crate) fn artwork_checks(
    ui: &AppWindow,
    c: &Rc<RefCell<Controller>>,
    capture: &mut dyn FnMut(&str) -> Result<Value, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let now = |art: Option<&str>, album: &str| {
        json!({"nowPlaying": {"title": "Song", "artist": "Band", "album": album, "playing": true, "artwork": art}, "devices": []})
    };
    let cover = artwork::sample_png(600, 600);
    let other = artwork::sample_png(500, 480);
    let feed = |state: Value| c.borrow_mut().follow(ui, Some(&state));
    let fingerprint = |v: Value| v["frame_fingerprint"].clone();
    let show = |page_media: bool| {
        if page_media {
            ui.invoke_home_open(HomeTile::Media);
        } else {
            ui.invoke_page_chosen(Page::Home);
            ui.global::<Focus>().set_main_index(1);
        }
        settle(ui);
    };
    // What a cover costs on this machine: decode and scale of a 600 px JPEG.
    let jpeg = artwork::sample(600, 600, image::ImageFormat::Jpeg);
    let started = std::time::Instant::now();
    let decoded = artwork::decode_scaled(&jpeg).ok_or("the sample JPEG decodes")?;
    eprintln!("[ui] artwork: 600x600 JPEG ({} bytes of text) decoded and scaled to {:?} in {} ms", jpeg.len(), decoded.size(), started.elapsed().as_millis());
    tap(ui, "Home")?;
    tap(ui, "Right")?;
    // The track without artwork: the placeholder on both.
    feed(now(None, "Album"));
    assert!(!ui.get_has_artwork());
    assert_eq!(ui.get_album().as_str(), "Album");
    let home_plain = fingerprint(capture("artwork-home-none")?);
    show(true);
    assert_eq!(ui.get_page(), Page::Media);
    let media_plain = fingerprint(capture("artwork-media-none")?);
    show(false);
    // The cover arrives.
    feed(now(Some(&cover), "Album"));
    assert!(ui.get_has_artwork());
    let (w, h) = {
        let size = ui.get_artwork().size();
        (size.width, size.height)
    };
    assert_eq!((w, h), (artwork::MAX_PX, artwork::MAX_PX), "the 600 px cover is scaled down");
    let home_art = fingerprint(capture("artwork-home")?);
    // Only a wide screen's Home has room for what plays; the CIC look has its title there, no cover.
    let on_home = ui.global::<Ui>().get_wide() && !ui.global::<Theme>().get_cic();
    assert_eq!(home_art != home_plain, on_home, "Home shows the cover");
    show(true);
    let media_art = fingerprint(capture("artwork-media")?);
    assert_ne!(media_art, media_plain, "the Media page shows the cover");
    show(false);
    // The same cover again, a patch later: nothing is decoded or changed.
    feed(now(Some(&cover), "Album"));
    assert!(ui.get_has_artwork());
    // Another album, old cover still published: back to the placeholder.
    feed(now(Some(&cover), "Next album"));
    assert!(!ui.get_has_artwork(), "a new album does not keep the old cover");
    assert_eq!(fingerprint(capture("artwork-home-stale")?), home_plain);
    // Its own cover arrives: shown, and a different picture.
    feed(now(Some(&other), "Next album"));
    assert!(ui.get_has_artwork());
    assert_eq!(fingerprint(capture("artwork-home-other")?) != home_art, on_home);
    // Not an image: the placeholder.
    feed(now(Some("AAAA"), "Next album"));
    assert!(!ui.get_has_artwork());
    show(true);
    let media_next = fingerprint(capture("artwork-media-undecodable")?);
    show(false);
    // The cover is withdrawn: the placeholder again, as before the first one.
    feed(now(Some(&cover), "Next album"));
    assert!(ui.get_has_artwork());
    feed(now(None, "Next album"));
    assert!(!ui.get_has_artwork());
    assert_eq!(fingerprint(capture("artwork-home-gone")?), home_plain);
    show(true);
    assert_eq!(fingerprint(capture("artwork-media-gone")?), media_next, "the placeholder as without any cover");
    show(false);
    tap(ui, "Home")?;
    // No core: the stand-alone track again.
    c.borrow_mut().follow(ui, None);
    assert!(!ui.get_has_artwork());
    Ok(())
}
