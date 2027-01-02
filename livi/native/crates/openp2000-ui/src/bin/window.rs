// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! A desktop window around the P2000 UI, to try it without a unit.
//!
//! It starts `openp2000-ui` the way the unit does (`--core`, the MCU
//! listener's lines on stdin) with a file as its framebuffer, shows that file,
//! and turns the mouse into the listener's touch lines. The UI drawn is the
//! unit's own; only the panel and the listener are stand-ins. No phone,
//! vehicle or audio service is started.
//!
//! ```sh
//! M=native/Cargo.toml
//! cargo build --manifest-path $M -p openp2000-ui
//! cargo run --manifest-path $M -p openp2000-ui --bin openp2000-window \
//!   --features simulator-window
//! ```
//!
//! Options: `--width N --height N` (default 400x240, the PCM 3.0's panel),
//! `--scale N` (default 2), `--setup` (show the first-start setup),
//! `--panel shifted,mirrored,swapped` (one or more: a touch panel that is off,
//! for the calibration), `--state DIR` (keep the settings and the calibration
//! there for the next start; without it they are gone with the window),
//! `--demo` (a phone, a track and a USB stick, made up; on the small panel the car's values too),
//! `--mcu DIR` (a checkout of OpenP2000: mouse and keys go through its
//! simulated MCU and the real listener instead of straight to the UI).
//! Keys: arrows, Enter, Escape (Back), H (Home), R (reverse gear on/off); with
//! `--demo` also P (a phone asks to pair) and C (the "Connecting" card). With
//! `--mcu` only what the PCM 3.0 has: Left and Right turn the knob, Enter
//! pushes it, Escape is Back.

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};
use slint::platform::Key;
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, SharedString};

slint::slint! {
    #[edition = "1.19"]
    export component Panel inherits Window {
        in property <image> frame;
        in property <length> panel-width;
        in property <length> panel-height;
        callback touch(bool, float, float);
        callback key(string, bool) -> bool;
        title: "OpenP2000";
        width: root.panel-width;
        height: root.panel-height;
        background: black;
        forward-focus: keys;
        keys := FocusScope {
            key-pressed(e) => {
                if (e.repeat) { return accept; }
                return root.key(e.text, true) ? accept : reject;
            }
            key-released(e) => { return root.key(e.text, false) ? accept : reject; }
            Image {
                width: 100%;
                height: 100%;
                source: root.frame;
                image-fit: fill;
                image-rendering: pixelated;
            }
            TouchArea {
                pointer-event(e) => {
                    if (e.button == PointerEventButton.left && e.kind == PointerEventKind.down) {
                        root.touch(true, self.mouse-x / self.width, self.mouse-y / self.height);
                    } else if (e.kind == PointerEventKind.up || e.kind == PointerEventKind.cancel) {
                        root.touch(false, 0, 0);
                    }
                }
                moved => { root.touch(true, self.mouse-x / self.width, self.mouse-y / self.height); }
            }
        }
    }
}

/// The running UI; stopped with the window.
struct Unit {
    child: Child,
    /// The simulated MCU between this window and the UI (`--mcu`).
    mcu: Option<Child>,
    /// To the simulated MCU, else to the UI; `None` once closed.
    lines: Option<ChildStdin>,
    dir: PathBuf,
    reverse: bool,
}

impl Unit {
    fn send(&mut self, line: &Value) {
        if let Some(lines) = &mut self.lines
            && let Err(e) = writeln!(lines, "{line}")
        {
            eprintln!("no more input is taken: {e}");
        }
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        // Not killed: it ends with its input, and takes the listener with it.
        drop(self.lines.take());
        if let Some(mcu) = &mut self.mcu {
            let _ = mcu.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// One axis as the PCM 3.x MCU sends it: an 8-bit panel value times 255.
fn raw(fraction: f32) -> u32 {
    (fraction.clamp(0.0, 1.0) * 255.0).round() as u32 * 255
}

/// What is wrong with the simulated panel, in the order given.
#[derive(Clone, Copy)]
enum Fault {
    Shifted,
    Mirrored,
    Swapped,
}

fn faults(text: &str) -> Option<Vec<Fault>> {
    text.split(',')
        .map(|name| match name {
            "shifted" => Some(Fault::Shifted),
            "mirrored" => Some(Fault::Mirrored),
            "swapped" => Some(Fault::Swapped),
            _ => None,
        })
        .collect()
}

/// Where such a panel feels a finger (fractions of the glass).
fn felt(faults: &[Fault], at: (f32, f32)) -> (f32, f32) {
    faults.iter().fold(at, |(x, y), fault| match fault {
        Fault::Shifted => (x * 0.85 + 0.1, y * 0.8 + 0.05),
        Fault::Mirrored => (1.0 - x, y),
        Fault::Swapped => (y, x),
    })
}

fn key_name(text: &str) -> Option<&'static str> {
    let is = |key: Key| text == SharedString::from(key).as_str();
    Some(match text {
        _ if is(Key::LeftArrow) => "Left",
        _ if is(Key::RightArrow) => "Right",
        _ if is(Key::UpArrow) => "Up",
        _ if is(Key::DownArrow) => "Down",
        _ if is(Key::Return) => "Enter",
        _ if is(Key::Escape) || is(Key::Backspace) => "Back",
        "h" | "H" => "Home",
        _ => return None,
    })
}

/// The framebuffer file (blue, green, red, alpha) as a picture. Holes for the
/// video layer are zeros and so stay transparent: black in this window.
fn picture(bgra: &[u8], width: u32, height: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(width, height);
    for (out, p) in buffer.make_mut_slice().iter_mut().zip(bgra.as_chunks::<4>().0) {
        *out = Rgba8Pixel::new(p[2], p[1], p[0], p[3]);
    }
    Image::from_rgba8(buffer)
}

/// `kept`: where the settings stay (`--state`). `calibrate`: the calibration
/// opens as on the unit, when none is saved; otherwise only when asked for.
/// `openp2000`: the checkout whose simulated MCU stands in between (`--mcu`).
fn start(
    size: (u32, u32),
    setup: bool,
    calibrate: bool,
    kept: Option<&Path>,
    demo: bool,
    openp2000: Option<&Path>,
) -> Result<Unit, Box<dyn std::error::Error>> {
    let simulator = std::env::current_exe()?.with_file_name("openp2000-ui");
    if !simulator.is_file() {
        return Err(format!("{} is not built", simulator.display()).into());
    }
    let player = openp2000.map(|dir| dir.join("kernel-boot/k612/tools/p2000-mcu-sim.py"));
    if let Some(player) = player.as_ref().filter(|p| !p.is_file()) {
        return Err(format!("--mcu: there is no {}", player.display()).into());
    }
    let dir = std::env::temp_dir().join(format!("openp2000-window-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let state = kept.unwrap_or(&dir);
    std::fs::create_dir_all(state)?;
    // Settings > Car as on the unit: the image's six values, and a tool that
    // takes every change and does nothing (there is no MCU to tell).
    let car = dir.join("car-settings.conf");
    std::fs::write(&car, "0x83=1\n0x8A=2\n0x84=0\n0x87=0\n0x93=1\n0x94=0\n")?;
    let mut mcu = player
        .map(|player| {
            Command::new("python3")
                .arg("-I")
                .arg(player)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
        })
        .transpose()?;
    let heard = mcu.as_mut().and_then(|mcu| mcu.stdout.take());
    let mut child = Command::new(simulator)
        .args(["--width", &size.0.to_string(), "--height", &size.1.to_string()])
        .args(["--core", "--core-wait", "0", "--no-headlight-night", "--exit-with-input"])
        // The small panel is the PCM 3.0's, the wide one the CIC's.
        .args(["--car", if size.0 < 600 { "pcm30" } else { "cic" }])
        .arg("--raw-framebuffer")
        .arg(dir.join("fb"))
        .arg("--output")
        .arg(dir.join("out"))
        // No LIVI core that happens to run on this computer.
        .env("LIVI_CORE_SOCKET", dir.join("no-core.sock"))
        .env("OPENP2000_PROFILE", "p2000")
        .env("OPENP2000_DEMO", if demo { "1" } else { "0" })
        .env("OPENP2000_SETUP", if setup { "1" } else { "0" })
        .env("OPENP2000_SETUP_FILE", state.join("setup.conf"))
        .env("OPENP2000_UI_SETTINGS_FILE", state.join("ui-settings.conf"))
        .env("OPENP2000_CAR_SETTINGS_DEFAULT", &car)
        .env("OPENP2000_CAR_SETTINGS_FILE", state.join("car-settings-changed.conf"))
        .env("OPENP2000_MCU_READY", "/usr/bin/true")
        // Settings > Audio > Equalizer likewise.
        .env("OPENP2000_DSP_TOOL", "/usr/bin/true")
        .env("OPENP2000_DSP_ENABLE", &car)
        .env("OPENP2000_DSP_FILE", state.join("dsp-eq.conf"))
        .env("OPENP2000_VOLUME_FILE", state.join("volume.conf"))
        .env("OPENP2000_REVCAM_FILE", state.join("revcam.conf"))
        .env("OPENP2000_TOUCH_FILE", state.join("touch.conf"))
        .env("OPENP2000_TYRES_FILE", state.join("tyres.conf"))
        .env("OPENP2000_CAR_PICTURE_FILE", state.join("car-picture.conf"))
        .env("OPENP2000_THEME_FILE", state.join("theme.conf"))
        .env("OPENP2000_HOME_PICTURE_DIR", &state)
        .env("OPENP2000_TOUCH_CALIBRATE", if calibrate { "" } else { "0" })
        .stdin(heard.map_or_else(Stdio::piped, Stdio::from))
        .stdout(Stdio::null())
        .spawn()?;
    let lines = mcu.as_mut().unwrap_or(&mut child).stdin.take();
    Ok(Unit {
        child,
        mcu,
        lines,
        dir,
        reverse: false,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut width, mut height, mut scale, mut setup) = (400u32, 240u32, 2u32, false);
    let (mut panel_faults, mut kept) = (Vec::new(), None::<PathBuf>);
    let (mut openp2000, mut demo) = (None::<PathBuf>, false);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut number = || -> Result<u32, Box<dyn std::error::Error>> {
            Ok(args.next().ok_or(format!("{arg} needs a number"))?.parse()?)
        };
        match arg.as_str() {
            "--width" => width = number()?,
            "--height" => height = number()?,
            "--scale" => scale = number()?.clamp(1, 4),
            "--setup" => setup = true,
            "--demo" => demo = true,
            "--panel" => {
                panel_faults = args
                    .next()
                    .as_deref()
                    .and_then(faults)
                    .ok_or("--panel needs shifted, mirrored or swapped, or several with commas")?;
            }
            "--state" => kept = Some(std::path::absolute(args.next().ok_or("--state needs a directory")?)?),
            "--mcu" => openp2000 = Some(args.next().ok_or("--mcu needs the OpenP2000 directory")?.into()),
            _ => return Err(format!("unknown argument {arg}").into()),
        }
    }
    let unit = Rc::new(RefCell::new(start(
        (width, height),
        setup,
        setup || !panel_faults.is_empty() || kept.is_some(),
        kept.as_deref(),
        demo,
        openp2000.as_deref(),
    )?));
    let framebuffer = unit.borrow().dir.join("fb");
    let panel = Panel::new()?;
    panel.set_panel_width((width * scale) as f32);
    panel.set_panel_height((height * scale) as f32);

    let u = unit.clone();
    let finger = RefCell::new(None);
    panel.on_touch(move |down, x, y| {
        let now = down.then(|| {
            let (x, y) = felt(&panel_faults, (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)));
            (raw(x), raw(y))
        });
        // As the listener: a line for a change only.
        if finger.replace(now) == now {
            return;
        }
        u.borrow_mut().send(&match now {
            Some((x, y)) => json!({"signal":"touch","pressed":true,"x":x,"y":y}),
            None => json!({"signal":"touch","pressed":false}),
        });
    });
    let u = unit.clone();
    panel.on_key(move |text, down| {
        let mut unit = u.borrow_mut();
        if let Some(name) = key_name(&text) {
            unit.send(&json!({"key":name,"pressed":down}));
        } else if text.eq_ignore_ascii_case("p") || text.eq_ignore_ascii_case("c") {
            if down {
                let what = if text.eq_ignore_ascii_case("p") { "pairing" } else { "connecting" };
                unit.send(&json!({"demo":what}));
            }
        } else if text.eq_ignore_ascii_case("r") {
            if down {
                unit.reverse = !unit.reverse;
                let on = unit.reverse;
                unit.send(&json!({"signal":"reverse","on":on}));
            }
        } else {
            return false;
        }
        true
    });

    let timer = slint::Timer::default();
    let weak = panel.as_weak();
    let mut last = Vec::new();
    let u = unit.clone();
    let car = slint::Timer::default();
    if demo && width < 600 && openp2000.is_none() {
        let (u, begun) = (unit.clone(), std::time::Instant::now());
        car.start(slint::TimerMode::Repeated, Duration::from_millis(200), move || {
            car_says(begun.elapsed().as_secs_f32()).iter().for_each(|line| u.borrow_mut().send(line));
        });
    }
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(25), move || {
        if let Ok(Some(status)) = u.borrow_mut().child.try_wait() {
            eprintln!("the UI ended: {status}");
            let _ = slint::quit_event_loop();
            return;
        }
        if let Some(frame) = changed(&framebuffer, &mut last, width, height)
            && let Some(panel) = weak.upgrade()
        {
            panel.set_frame(frame);
        }
    });
    panel.run()?;
    Ok(())
}

/// Two parts of a recorded drive with a 997.2 in half a minute: how it gets warm, and a faster
/// stretch. The second; lever and gear; engine speed, coolant, oil temperature and pressure,
/// battery, fuel, outside, consumption (0: none yet) and way.
const DRIVE: [(f32, u32, [f32; 9]); 18] = [
    (0.0, 0x80, [1252.0, 12.75, 13.0, 4.08, 14.8, 51.0, 13.0, 0.0, 0.0]),
    (3.0, 0x51, [698.0, 32.25, 16.0, 1.56, 14.8, 50.5, 13.0, 0.0, 0.0]),
    (5.0, 0x77, [657.0, 45.0, 26.0, 1.48, 14.5, 50.5, 13.0, 0.0, 0.0]),
    (7.0, 0x52, [1318.0, 59.25, 43.0, 2.32, 14.9, 50.5, 7.0, 25.2, 0.5]),
    (9.0, 0x58, [2066.0, 69.75, 55.0, 3.48, 14.9, 50.0, 6.5, 16.62, 2.3]),
    (11.0, 0x59, [1998.0, 81.0, 67.0, 2.24, 15.0, 50.0, 7.0, 13.1, 5.1]),
    (13.0, 0x59, [1698.0, 84.0, 78.0, 2.56, 15.0, 50.0, 6.0, 11.92, 9.1]),
    (15.0, 0x53, [4507.0, 84.0, 81.0, 3.04, 14.7, 48.5, 6.0, 10.9, 18.1]),
    (17.0, 0x54, [3735.0, 84.0, 84.0, 3.08, 15.0, 48.5, 6.0, 10.9, 18.1]),
    (18.5, 0x58, [2651.0, 84.0, 84.0, 2.76, 14.9, 48.0, 6.0, 11.26, 18.9]),
    (20.0, 0x58, [2953.0, 84.75, 86.0, 2.48, 14.8, 48.0, 6.0, 11.43, 19.9]),
    (21.5, 0xd5, [4432.0, 85.5, 86.0, 2.96, 14.9, 48.0, 6.0, 11.43, 21.0]),
    (23.0, 0x58, [3111.0, 83.25, 89.0, 2.56, 14.8, 48.0, 6.0, 11.85, 22.3]),
    (24.5, 0x59, [2116.0, 84.0, 86.0, 2.12, 14.6, 48.0, 6.5, 11.44, 24.8]),
    (26.0, 0x59, [2020.0, 82.5, 84.0, 2.12, 14.6, 48.5, 7.5, 10.75, 29.5]),
    (27.5, 0xd5, [4208.0, 84.0, 84.0, 2.92, 14.8, 48.0, 7.5, 10.87, 30.7]),
    (29.0, 0x55, [2655.0, 83.25, 84.0, 1.96, 14.8, 48.0, 7.0, 10.67, 31.6]),
    (31.0, 0x51, [680.0, 81.75, 84.0, 1.6, 14.9, 48.5, 7.0, 10.7, 31.6]),
];

/// What the MCU passes on at this moment of it, over and over; between two rows the way from one
/// to the other.
fn car_says(at: f32) -> Vec<Value> {
    let at = at % DRIVE[DRIVE.len() - 1].0;
    let next = DRIVE.iter().position(|row| at < row.0).unwrap_or(DRIVE.len() - 1);
    let (from, to) = (&DRIVE[next - 1], &DRIVE[next]);
    let part = (at - from.0) / (to.0 - from.0);
    let [rpm, coolant, oil, pressure, volts, fuel, outside, used, way] =
        std::array::from_fn(|i| from.2[i] + (to.2[i] - from.2[i]) * part);
    let raw = |value: f32| value.round() as u32;
    let (rpm, coolant, way) = (raw(rpm * 4.0), raw((coolant + 48.0) / 0.75 * 16.0), raw(way * 80.0));
    let used = if from.2[7] == 0.0 { 0x3fff } else { raw(used * 100.0) };
    let clock = 14 * 3600 + at as u32;
    let can = |id: u32, d: [u32; 8]| json!({"signal":"can","bus":0,"id":id,"age":0,"d":d});
    vec![
        json!({"signal":"mcu","format":2,"minor":1,"build":4,"slots":9,"platform":"porsche-pcm30"}),
        can(0x311, [0, 128, 0, 0, 0, raw(oil + 60.0), raw(pressure / 0.04), 40]),
        can(0x211, [rpm & 0xff, rpm >> 8, from.1, 0, coolant >> 4, coolant << 4 & 0xff, 0, 0]),
        can(0x240, [0, 0, raw(fuel * 2.0), raw((outside + 50.0) * 2.0), 0, 0, 0, 0]),
        can(0x300, [0, 0, 0, 0, 0, 0, raw(volts * 10.0), 0]),
        can(0x66d, [used & 0xff, used >> 8, 0, 0, way & 0xff, way >> 8, 0, 0]),
        can(0x301, [150, 3, 0, 0, clock / 3600, clock / 60 % 60, clock % 60, 0]),
    ]
}

/// The framebuffer's picture if it is not the one last seen.
fn changed(path: &Path, last: &mut Vec<u8>, width: u32, height: u32) -> Option<Image> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.len() != (width * height * 4) as usize || bytes == *last {
        return None;
    }
    let image = picture(&bytes, width, height);
    *last = bytes;
    Some(image)
}
