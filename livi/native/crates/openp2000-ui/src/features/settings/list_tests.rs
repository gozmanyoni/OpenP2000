// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::*;

const W: usize = 1280;
const H: usize = 480;

/// One frame as the `--core` loop draws it on the unit (a reused buffer,
/// only what changed): the pixels drawn, 0 when nothing was.
fn frame(window: &MinimalSoftwareWindow, pixels: &mut [PremultipliedRgbaColor]) -> u32 {
    advance(16);
    let mut drawn = 0;
    window.draw_if_needed(|r| {
        drawn = r
            .render(pixels, W)
            .iter()
            .map(|(_, s)| s.width * s.height)
            .sum();
    });
    drawn
}

/// The same screen drawn whole into a new buffer (the next partial
/// frame is then a whole one again).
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

/// The settings menu's large picture follows when the knob rests; the mark at once.
#[test]
fn the_menus_picture_waits_for_the_knob_and_a_page_does_not_wait_for_its_picture() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(PhysicalSize::new(W as u32, H as u32));
    ui.show().unwrap();
    let mut c = Controller::new();
    let key = |c: &mut Controller, name: &str| {
        let text = key_text(name).unwrap();
        c.key(&ui, text.as_str(), true);
        c.key(&ui, text.as_str(), false);
    };
    c.open_page(&ui, Page::Settings);
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    while frame(&window, &mut pixels) > 0 {}
    assert!(!picture_due(&ui));
    // To System, faster than the picture follows: only the list is drawn
    // (it scrolls for the last row), nothing at the picture's place.
    let right = |p: &[PremultipliedRgbaColor]| {
        p.chunks(W).flat_map(|l| l[W * 6 / 10..].iter().map(|c| (c.red, c.green, c.blue))).collect::<Vec<_>>()
    };
    let before = right(&pixels);
    let at = c.rows.iter().position(|r| r.label == "System").unwrap();
    for step in 0..=at {
        key(&mut c, "Down");
        let drawn = frame(&window, &mut pixels);
        assert!(drawn > 0 && drawn < (W * H / 2) as u32, "step {step}: {drawn} px");
        assert!(right(&pixels) == before, "step {step}");
        assert!(picture_due(&ui), "step {step}");
    }
    // The knob rests: one frame with the picture, then none.
    advance(200);
    assert!(!picture_due(&ui));
    assert!(frame(&window, &mut pixels) > 0);
    assert!(right(&pixels) != before);
    assert_eq!(frame(&window, &mut pixels), 0);
    // What is up then is the whole picture.
    let rgb = |p: &[PremultipliedRgbaColor]| p.iter().map(|c| (c.red, c.green, c.blue)).collect::<Vec<_>>();
    assert!(rgb(&pixels) == rgb(&whole(&window)));
    frame(&window, &mut pixels);
    // A push while a picture is owed: the page has its own at once.
    key(&mut c, "Up");
    key(&mut c, "Down");
    key(&mut c, "Up");
    frame(&window, &mut pixels);
    assert!(picture_due(&ui));
    key(&mut c, "Enter");
    frame(&window, &mut pixels);
    assert!(!picture_due(&ui));
    // Away from Settings with one owed: the loop does not go on ticking.
    c.open_page(&ui, Page::Settings);
    frame(&window, &mut pixels);
    key(&mut c, "Down");
    key(&mut c, "Down");
    frame(&window, &mut pixels);
    ui.set_page(Page::Home);
    assert!(!picture_due(&ui));
    ui.set_page(Page::Settings);
    frame(&window, &mut pixels);
    advance(200);
    frame(&window, &mut pixels);
    assert!(!picture_due(&ui), "back on the page, the picture comes");
    assert!(rgb(&pixels) == rgb(&whole(&window)));
}

#[test]
fn a_knob_step_on_a_long_list_repaints_two_rows_once_and_shows_where_the_knob_is() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
    slint::platform::set_platform(Box::new(FramebufferPlatform(window.clone()))).unwrap();
    let ui = AppWindow::new().unwrap();
    window.set_size(PhysicalSize::new(W as u32, H as u32));
    ui.show().unwrap();
    ui.set_page(Page::Settings);
    // A page as long as About: an info row per stop, Back first.
    let s = ui.global::<SettingsState>();
    s.set_kind(ScreenKind::List);
    s.set_title("About".into());
    s.set_can_back(true);
    let n = 22;
    s.set_focus_rows(ModelRc::from(Rc::new(VecModel::from(
        (0..n).collect::<Vec<_>>(),
    ))));
    s.set_rows(ModelRc::from(Rc::new(VecModel::from(
        (0..n)
            .map(|i| RowData {
                kind: RowKind::Info,
                label: format!("Line {i}").into(),
                value: "a value".into(),
                focus_at: i,
                tool_offset: -1,
                enabled: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    ))));
    let focus = ui.global::<Focus>();
    focus.set_zone(FocusZone::Main);
    focus.set_main_index(1);
    let mut pixels = vec![PremultipliedRgbaColor::default(); W * H];
    assert!(frame(&window, &mut pixels) > 0);
    assert_eq!(frame(&window, &mut pixels), 0, "nothing to draw at rest");

    // A row is about 58 px high here. A step between two rows on the
    // screen repaints those two (and Back's icon), not the whole list
    // (about 425,000 px), and leaves nothing for a second frame.
    let two_rows = 2 * W as u32 * 60;
    for at in 2..5 {
        focus.set_main_index(at);
        let drawn = frame(&window, &mut pixels);
        assert!(drawn > 0 && drawn <= two_rows, "step to {at}: {drawn} px");
        assert_eq!(
            frame(&window, &mut pixels),
            0,
            "no second frame after the step to {at}"
        );
    }

    // Steps that came together (a fast turn), then one frame: the list
    // scrolled to the last of them, nothing left over.
    for at in 5..n {
        focus.set_main_index(at);
        advance(16);
    }
    assert!(frame(&window, &mut pixels) > 0);
    assert_eq!(
        frame(&window, &mut pixels),
        0,
        "no frame after the one for the steps"
    );
    // What the partial frames left on the screen is the whole picture.
    let rgba = |p: &[PremultipliedRgbaColor]| -> Vec<[u8; 4]> {
        p.iter()
            .map(|c| [c.red, c.green, c.blue, c.alpha])
            .collect()
    };
    assert!(
        rgba(&pixels) == rgba(&whole(&window)),
        "the screen shows the last step"
    );

    // The connecting spinner (the same window: one platform a process).
    ui.set_page(Page::Home);
    show_connecting(&ui, 1.0, "iPhone", 0);
    let o = ui.global::<OverlayState>();
    assert_eq!(o.get_connect_rings().row_count(), spinner::PICTURES, "a picture for each step and one at rest");
    let side = o.get_connect_ring_side() as u32;
    assert!(side > 40, "ring side {side}");
    assert!(frame(&window, &mut pixels) > 0, "the card appears");
    assert_eq!(frame(&window, &mut pixels), 0, "and rests");
    // (one pixel more each way: the image can lie between two pixels)
    let ring_px = (side + 1) * (side + 1);
    for step in 1..=2 * connecting::STEPS as i32 {
        show_connecting(&ui, 1.0, "iPhone", step % connecting::STEPS as i32);
        let drawn = frame(&window, &mut pixels);
        // One step repaints the ring's square and nothing else: not the
        // card, the text or the page below.
        assert!(drawn > 0 && drawn <= ring_px, "step {step}: {drawn} px of {ring_px}");
        assert_eq!(frame(&window, &mut pixels), 0, "no second frame after step {step}");
    }
    // Showing it again does not make the pictures again.
    let first = o.get_connect_rings().row_data(0).unwrap();
    show_connecting(&ui, 1.0, "iPhone", 0);
    assert!(o.get_connect_rings().row_data(0).unwrap() == first);
    // The ring is on the screen: the pixels where the head is are the accent.
    frame(&window, &mut pixels);
    let (w, h) = (W as f32, H as f32);
    let diameter = o.get_ring_diameter();
    let (cx, cy) = (w / 2.0, h / 2.0 - (0.5 - 0.345) * (h * 0.72).min(388.0 * ui.global::<Ui>().get_nbt_scale()));
    let head = pixels[((cy - diameter / 2.0) as usize) * W + cx as usize];
    let behind = pixels[((cy - diameter / 2.0 - 12.0) as usize) * W + cx as usize];
    assert!(head.alpha == 255 && head.red > 150 && head.red > behind.red, "head {head:?} behind {behind:?}");

    // The flip to the phone's picture: no render, one run of zeros.
    show_connecting(&ui, 0.0, "", 0);
    frame(&window, &mut pixels);
    ui.global::<SettingsState>().set_kind(ScreenKind::List);
    let c = Controller::new();
    let path = std::env::temp_dir().join(format!("openp2000-blank-{}.bin", std::process::id()));
    std::fs::write(&path, vec![0xcc; W * H * 4]).unwrap();
    FRAMEBUFFER.with(|fb| *fb.borrow_mut() = Some(LinuxFramebuffer::raw(&path, W as u32, H as u32).unwrap()));
    let written = || std::fs::read(&path).unwrap();
    show_video_through(true);
    UNWRITTEN.with(|u| u.set(false));
    ui.set_page(Page::Projection);
    ui.set_phone(PhoneState::Streaming);
    assert!(page_is_blank(&ui, &c, false));
    // The page is what the predicate says: nothing drawn on any pixel.
    let page = whole(&window);
    assert!(page.iter().all(|p| p.alpha == 0), "the phone's page has no pixel");
    // Taken care of without a render: the display is all zeros, and the
    // renderer still has the change owed.
    assert!(flip_blank(&ui, &c, false));
    assert!(written().iter().all(|b| *b == 0), "all holes");
    assert!(BLANK.with(Cell::get) && UNWRITTEN.with(Cell::get));
    // While it stays blank nothing is written and nothing rendered.
    std::fs::write(&path, vec![0xcc; W * H * 4]).unwrap();
    ui.global::<OverlayState>().set_connect_text("x".into());
    assert!(flip_blank(&ui, &c, false));
    assert!(written().iter().all(|b| *b == 0xcc), "not written again");
    // Anything that could draw a pixel, or a start-up hold, says no.
    for disturb in 0..6 {
        match disturb {
            0 => ui.set_held(true),
            1 => ui.set_video_shown(true),
            2 => ui.set_mirrored(true),
            3 => ui.global::<SetupState>().set_shown(true),
            4 => ui.global::<OverlayState>().set_level_shown(true),
            _ => ui.global::<OverlayState>().set_connect_alpha(0.5),
        }
        assert!(!page_is_blank(&ui, &c, false), "disturbance {disturb}");
        match disturb {
            0 => ui.set_held(false),
            1 => ui.set_video_shown(false),
            2 => ui.set_mirrored(false),
            3 => ui.global::<SetupState>().set_shown(false),
            4 => ui.global::<OverlayState>().set_level_shown(false),
            _ => ui.global::<OverlayState>().set_connect_alpha(0.0),
        }
    }
    assert!(!page_is_blank(&ui, &c, true), "the reverse view covers it");
    ui.set_phone(PhoneState::Connected);
    assert!(!page_is_blank(&ui, &c, false), "a phone without a picture draws its page");
    ui.set_phone(PhoneState::Streaming);
    // Home has the gauges at the right, but not under anything.
    ui.set_page(Page::Home);
    assert!(home_is_clear(&ui, &c, false) && !home_is_clear(&ui, &c, true) && !page_is_blank(&ui, &c, false));
    ui.global::<OverlayState>().set_level_shown(true);
    assert!(!home_is_clear(&ui, &c, false), "the volume");
    ui.global::<OverlayState>().set_level_shown(false);
    ui.set_page(Page::Settings);
    assert!(!home_is_clear(&ui, &c, false) && telemetry_wanted(&ui, &c, false).is_none());
    ui.set_page(Page::Home);
    frame(&window, &mut pixels);
    let used = |pixels: &[PremultipliedRgbaColor]| (0..H).any(|y| pixels[y * W + W - 384..][..384].iter().any(|p| p.red.max(p.green).max(p.blue) > 40));
    assert!(used(&whole(&window)), "the picture and the clock");
    ui.set_home_gauges(384.0 / ui.window().scale_factor());
    for index in 0..3 {
        ui.global::<Focus>().set_main_index(index);
        assert!(!used(&whole(&window)), "nothing is drawn where the gauges are: tile {index}");
    }
    ui.set_home_gauges(0.0);
    ui.set_page(Page::Projection);
    // A warning of the car is up on every page, and none of it stays behind.
    {
        let blue = PremultipliedRgbaColor { red: 10, green: 20, blue: 250, alpha: 255 };
        let (bx, by, bw, bh) = (100, 12, 60, 40);
        let mut banner = vec![blue; bw * bh];
        banner[0] = PremultipliedRgbaColor::default();
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&written()[(y * W + x) * 4..][..4]).unwrap();
        let shown = || {
            let all = written();
            (by..by + bh).map(|y| all[(y * W + bx) * 4..][..bw * 4].chunks(4).filter(|p| **p == [250, 20, 10, 255]).count()).sum::<usize>()
        };
        // (the knob's mark on Home still moves)
        let at_rest = || {
            advance(2000);
            whole(&window);
        };
        at_rest();
        BLANK.with(|b| b.set(false));
        put_up((bx, by, bw, bh), banner);
        assert!(flip_blank(&ui, &c, false));
        assert_eq!((shown(), at(bx, by), at(bx - 1, by)), (bw * bh - 1, [0; 4], [0; 4]), "over the phone, holes around");
        // Home comes: written around the banner, whole or in part.
        ui.set_page(Page::Home);
        assert!(!flip_blank(&ui, &c, false));
        let page = whole(&window);
        SHADOW.with(|s| *s.borrow_mut() = page.clone());
        let expect = |x: usize, y: usize| visible(&page[y * W + x], HOLES.with(Cell::get), OVER_VIDEO.with(Cell::get)).map_or([0; 4], |(r, g, b)| [b, g, r, 255]);
        for rect in [(0, 0, W, H), (90, 20, 30, 5), (120, 0, 200, 30), (0, 200, 50, 50), (110, 20, 4, 4)] {
            FRAMEBUFFER.with(|fb| write_around(fb.borrow().as_ref().unwrap(), &page, rect)).unwrap();
            assert_eq!((shown(), at(bx, by), at(bx - 1, by)), (bw * bh - 1, expect(bx, by), expect(bx - 1, by)), "{rect:?}");
        }
        take_down();
        let all = written();
        assert!((0..W * H).all(|i| all[i * 4..][..4] == expect(i % W, i / W)), "the page, whole");
        take_down();
        ui.set_page(Page::Projection);
        at_rest();
        assert!(flip_blank(&ui, &c, false) && written().iter().all(|b| *b == 0));
    }
    // Leaving the blank page: the ordinary frame, written whole.
    ui.set_page(Page::Home);
    UNWRITTEN.with(|u| u.set(false));
    assert!(!flip_blank(&ui, &c, false));
    assert!(!BLANK.with(Cell::get) && UNWRITTEN.with(Cell::get), "the next frame is the whole screen");
    FRAMEBUFFER.with(|fb| *fb.borrow_mut() = None);
    show_video_through(false);
    UNWRITTEN.with(|u| u.set(false));
    std::fs::remove_file(path).unwrap();
}
