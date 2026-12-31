// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! A frame: rendered, written to the display or, in the simulator, to a file with its state.

use crate::*;

thread_local! {
    pub(crate) static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    pub(crate) static FRAMEBUFFER: RefCell<Option<LinuxFramebuffer>> = const { RefCell::new(None) };
    pub(crate) static DUMP_FRAMES: Cell<bool> = const { Cell::new(true) };
    pub(crate) static LAST_FRAME_FINGERPRINT: Cell<u64> = const { Cell::new(0) };
    pub(crate) static LAST_STATE_BYTES: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    // The frame Slint renders into, kept between frames so that only changed
    // regions are repainted and copied to the display (FAST mode).
    pub(crate) static SHADOW: RefCell<Vec<PremultipliedRgbaColor>> = const { RefCell::new(Vec::new()) };
    // Interactive framebuffer mode: partial repaint, no frame dumps, and a
    // fingerprint folded over changed regions only.
    pub(crate) static FAST: Cell<bool> = const { Cell::new(false) };
    pub(crate) static LAST_FRAME_TIMING: Cell<(u32, u32, u32, u32)> = const { Cell::new((0, 0, 0, 0)) };
    // `--core`, while the page that shows the phone is up: pixels the UI leaves
    // fully transparent are written as zeros, so the video layer under the UI
    // layer shows through them (`show_video_through`).
    pub(crate) static HOLES: Cell<bool> = const { Cell::new(false) };
    // `--core`: the UI layer lies over live video and has a black colour key;
    // opaque pixels are kept off the key (`off_the_key`).
    pub(crate) static OVER_VIDEO: Cell<bool> = const { Cell::new(false) };
    // `--core` start-up: while set, frames are rendered but nothing is written
    // to the display, so that the first frame written is the right one once
    // core has said which side is in front (`core_link::Hold`).
    pub(crate) static HOLD: Cell<bool> = const { Cell::new(false) };
    /// The car's warning on the screen, over every page (`write_around`).
    pub(crate) static BANNER: RefCell<Option<(notice::Place, Vec<PremultipliedRgbaColor>)>> = const { RefCell::new(None) };
    // A frame was rendered while held: the next write is the whole frame.
    pub(crate) static UNWRITTEN: Cell<bool> = const { Cell::new(false) };
    // The `--core` loop wants the frame and nothing about it: `snapshot`
    // builds no status and writes no `state.json` (nobody reads them there;
    // they were a JSON build and two file operations after every frame).
    pub(crate) static LEAN: Cell<bool> = const { Cell::new(false) };
    // `--core`: the display holds the all-hole frame of the phone's page, written
    // without rendering it (`flip_blank`). The renderer has not seen that page
    // yet; its next frame is the whole screen again.
    pub(crate) static BLANK: Cell<bool> = const { Cell::new(false) };
}

/// Where a helper thread wakes the `--core` loop (`Msg::Redraw`).
pub(crate) static WAKE: std::sync::Mutex<Option<std::sync::mpsc::Sender<core_link::Msg>>> = std::sync::Mutex::new(None);

pub(crate) struct FramebufferPlatform(pub(crate) Rc<MinimalSoftwareWindow>);

impl Platform for FramebufferPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

pub(crate) fn advance(ms: u64) {
    CLOCK.with(|clock| clock.set(clock.get() + Duration::from_millis(ms)));
    slint::platform::update_timers_and_animations();
}

/// One frame's time for timers and animations before a frame is drawn (the
/// home screen has no paging animation to wait for any more).
pub(crate) fn settle(_ui: &AppWindow) {
    advance(16);
}

/// For a settings helper thread: wakes the `--core` loop to draw the open
/// page again (`Msg::Redraw`); without `--core` nothing (the checks redraw).
pub(crate) fn redraw_later() -> impl Fn() + Send + Clone + 'static {
    || {
        if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
            let _ = tx.send(core_link::Msg::Redraw);
        }
    }
}

/// For the cover thread: wakes the `--core` loop when a picture is decoded
/// (`Msg::Cover`).
pub(crate) fn cover_ready() -> impl Fn() + Send + 'static {
    || {
        if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
            let _ = tx.send(core_link::Msg::Cover);
        }
    }
}

pub(crate) fn state(ui: &AppWindow, c: &Controller, width: u32, height: u32) -> Value {
    json!({"product":"OpenP2000","width":width,"height":height,"page":format!("{:?}",ui.get_page()),
        "home_tiles":ui.get_home_tiles().iter().map(|t|format!("{t:?}")).collect::<Vec<_>>(),"focus_zone":format!("{:?}",ui.global::<Focus>().get_zone()),
        "focus_index":ui.global::<Focus>().get_main_index(),
        "editing":ui.global::<Focus>().get_editing(),"settings_title":ui.global::<SettingsState>().get_title().as_str(),
        "settings_depth":c.route.len(),"pressed_events":c.pressed,"released_events":c.released,"held_keys":c.held.len(),
        "activations":c.activations,"unavailable_actions":c.unavailable_actions,
        "phone":if ui.get_phone()==PhoneState::Streaming{"streaming"}else{"disconnected"},
        "device_connected":c.status.connected>0,"paired_devices":c.status.paired,"active_phone":c.status.phone,
        "track":ui.get_track_title().as_str(),"artist":ui.get_artist().as_str(),"playing":ui.get_playing(),
        "settings_rows":if ui.get_page()==Page::Settings{c.rows.iter().map(|r|json!({"label":r.label,"value":r.value,"kind":format!("{:?}",r.kind),"enabled":r.enabled,"checked":r.checked})).collect()}else{Vec::new()},
        "projection":if ui.get_simulator_replay_active(){"simulator_replay"}else{"not_connected"},
        "replay_label":ui.get_simulator_replay_label().as_str(),
        "reverse":ui.global::<ReverseState>().get_shown(),
        "setup":c.setup_state(),"setup_shown":ui.global::<SetupState>().get_shown(),
        "touch_calibration":ui.global::<TouchCalibrationState>().get_active(),"clock":ui.get_clock().as_str(),
        "renderer":"Slint software","hardware_decode_qualified":false})
}

pub(crate) fn atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, data)?;
    std::fs::rename(temp, path)
}

pub(crate) fn snapshot(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    c: &Controller,
    out: &Path,
    width: u32,
    height: u32,
    name: Option<&str>,
) -> Result<Value, Box<dyn std::error::Error>> {
    settle(ui);
    let dump = DUMP_FRAMES.with(Cell::get) || name.is_some();
    if dump {
        window.request_redraw();
    }
    let fast = FAST.with(Cell::get);
    let pixel_count = width as usize * height as usize;
    let mut shadow = SHADOW.with(|s| std::mem::take(&mut *s.borrow_mut()));
    if shadow.len() != pixel_count {
        shadow = vec![PremultipliedRgbaColor::default(); pixel_count];
        window.request_redraw();
    } else if !fast {
        // Full-repaint mode starts every frame from a cleared buffer, as before.
        shadow.fill(PremultipliedRgbaColor::default());
    }
    trace::mark("snapshot: settle and buffer alloc");
    let usage_before = frame_log::enabled().then(frame_log::thread_usage);
    let started = std::time::Instant::now();
    let mut region = None;
    window.draw_if_needed(|r| {
        region = Some(r.render(&mut shadow, width as usize));
    });
    let render_us = started.elapsed().as_micros() as u32;
    trace::mark("snapshot: draw_if_needed (render)");
    let rendered = region.is_some();
    // Held (start-up of `--core`): render, keep the frame, write nothing. The
    // first write after the hold is the whole frame as it then is.
    let held = HOLD.with(Cell::get);
    if rendered && held {
        UNWRITTEN.with(|u| u.set(true));
    }
    let flush = !held && UNWRITTEN.with(|u| u.replace(false));
    // Changed rectangles, clipped to the frame; the whole frame outside FAST mode.
    let rects: Vec<(usize, usize, usize, usize)> = match &region {
        _ if flush => vec![(0, 0, width as usize, height as usize)],
        Some(region) if fast => region
            .iter()
            .filter_map(|(pos, size)| {
                let x = (pos.x.max(0) as usize).min(width as usize);
                let y = (pos.y.max(0) as usize).min(height as usize);
                let w = (size.width as usize).min(width as usize - x);
                let h = (size.height as usize).min(height as usize - y);
                (w > 0 && h > 0).then_some((x, y, w, h))
            })
            .collect(),
        Some(_) => vec![(0, 0, width as usize, height as usize)],
        None => Vec::new(),
    };
    // Partial repaint leaves a pixel row or column cleared but not redrawn
    // where an item ends between two pixels (`seams`): draw those again as
    // whole pixels and write them with this frame.
    let mut rects = rects;
    if fast && rendered && !HOLES.with(Cell::get) && rects.iter().any(|&rect| unpainted_edge(&shadow, width as usize, rect)) {
        let strips = seams(&shadow, width as usize, height as usize, &rects);
        if !strips.is_empty() {
            use i_slint_core::lengths::{LogicalPoint, LogicalRect, LogicalSize};
            use i_slint_core::renderer::RendererSealed;
            let scale = window.scale_factor();
            window.request_redraw();
            window.draw_if_needed(|r| {
                for &(x, y, w, h) in &strips {
                    let rect = LogicalRect::new(
                        LogicalPoint::new(x as f32 / scale, y as f32 / scale),
                        LogicalSize::new(w as f32 / scale, h as f32 / scale),
                    );
                    r.mark_dirty_region(rect.into());
                }
                r.render(&mut shadow, width as usize);
            });
            rects.extend(strips);
            trace::mark("snapshot: seams redrawn");
        }
    }
    let pixels = &shadow;
    let usage = usage_before.map(|before| (before, frame_log::thread_usage()));
    let mut result: Result<(), Box<dyn std::error::Error>> = Ok(());
    if rendered || flush {
        let write_started = std::time::Instant::now();
        result = FRAMEBUFFER.with(|fb| -> Result<(), Box<dyn std::error::Error>> {
            if let Some(fb) = fb.borrow().as_ref()
                && !held
            {
                for &(x, y, w, h) in &rects {
                    write_around(fb, pixels, (x, y, w, h))?;
                }
            }
            Ok(())
        });
        let write_us = write_started.elapsed().as_micros() as u32;
        let write_ms = write_us / 1000;
        trace::mark("snapshot: framebuffer write");
        let dirty: usize = rects.iter().map(|r| r.2 * r.3).sum();
        if let Some(usage) = usage {
            frame_log::line(render_us, usage, write_us, dirty, rects.len(), held);
        }
        LAST_FRAME_TIMING.with(|t| t.set((render_us, write_ms, dirty as u32, rects.len() as u32)));
        let fold = |h: u64, p: &PremultipliedRgbaColor| {
            [p.red, p.green, p.blue]
                .into_iter()
                .fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
        };
        // (the core loop has no use for it, and it reads all that was drawn again)
        let fingerprint = if LEAN.with(Cell::get) {
            0
        } else if fast {
            // Changes whenever a changed region differs; not a whole-frame hash.
            // Each region's place and every eighth pixel of it: folding every
            // pixel took longer than writing them (a scrolled list is about
            // 500,000 px on each knob step) and only says that a frame changed.
            let mut h = LAST_FRAME_FINGERPRINT.with(Cell::get) | 1;
            for &(x, y, w, hgt) in &rects {
                h = [x, y, w, hgt]
                    .into_iter()
                    .fold(h, |h, v| (h ^ v as u64).wrapping_mul(0x100000001b3));
                for row in y..y + hgt {
                    let start = row * width as usize + x;
                    h = pixels[start..start + w].iter().step_by(8).fold(h, fold);
                }
            }
            h
        } else {
            pixels.iter().fold(0xcbf29ce484222325_u64, fold)
        };
        LAST_FRAME_FINGERPRINT.with(|value| value.set(fingerprint));
    }
    if rendered && result.is_ok() {
        result = (|| -> Result<(), Box<dyn std::error::Error>> {
        if dump {
            let rgba: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.red, p.green, p.blue, 255])
                .collect();
            let rgb: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.red, p.green, p.blue])
                .collect();
            let bgra: Vec<u8> = pixels
                .iter()
                .flat_map(|p| [p.blue, p.green, p.red, 255])
                .collect();
            let rgb565: Vec<u8> = pixels
                .iter()
                .flat_map(|p| {
                    (((u16::from(p.red) >> 3) << 11)
                        | ((u16::from(p.green) >> 2) << 5)
                        | (u16::from(p.blue) >> 3))
                        .to_le_bytes()
                })
                .collect();
            let image =
                image::RgbaImage::from_raw(width, height, rgba).ok_or("invalid frame size")?;
            let temporary = out.join("frame.tmp.png");
            image.save(&temporary)?;
            std::fs::rename(temporary, out.join("frame.png"))?;
            atomic(&out.join("frame.rgb"), &rgb)?;
            atomic(&out.join("frame.bgra"), &bgra)?;
            atomic(&out.join("frame.rgb565"), &rgb565)?;
        }
        Ok(())
        })();
    }
    SHADOW.with(|s| *s.borrow_mut() = shadow);
    result?;
    if LEAN.with(Cell::get) {
        return Ok(Value::Null);
    }
    let mut status = state(ui, c, width, height);
    let (render_us, write_ms, dirty, rect_count) = LAST_FRAME_TIMING.with(Cell::get);
    status["display_held"] = held.into();
    status["frame_timing"] = json!({"rendered": rendered, "render_ms": render_us / 1000, "render_us": render_us, "write_ms": write_ms, "changed_pixels": dirty, "rectangles": rect_count});
    status["frame_fingerprint"] = LAST_FRAME_FINGERPRINT
        .with(|value| format!("{:016x}", value.get()))
        .into();
    status["framebuffer"]=FRAMEBUFFER.with(|fb|fb.borrow().as_ref().map_or(Value::Null,|fb|json!({"width":fb.var.xres,"height":fb.var.yres,"bits_per_pixel":fb.var.bits_per_pixel,"line_length":fb.fix.line_length,"xoffset":fb.var.xoffset,"yoffset":fb.var.yoffset})));
    let bytes = serde_json::to_vec_pretty(&status)?;
    LAST_STATE_BYTES.with(|previous| -> std::io::Result<()> {
        if *previous.borrow() != bytes {
            atomic(&out.join("state.json"), &bytes)?;
            *previous.borrow_mut() = bytes;
        }
        Ok(())
    })?;
    if let Some(name) = name {
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err("snapshot name must contain letters, digits, - or _".into());
        }
        std::fs::copy(out.join("frame.png"), out.join(format!("{name}.png")))?;
        atomic(
            &out.join(format!("{name}.json")),
            &serde_json::to_vec_pretty(&status)?,
        )?;
    }
    Ok(status)
}
