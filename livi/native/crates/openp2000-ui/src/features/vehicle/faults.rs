// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Vehicle > Fault codes: asks the car's units, one after the other, through
//! an MCU application that can (minor number 2 of the openp2000-mcu project), and
//! puts their answers together. On a thread of its own, only when the driver asked.
//!
//! `p2000-mcu-ready --fault-codes read --unit 12` sends the request; the MCU knows
//! which bytes that is on the car's bus. The listener writes what comes back:
//!
//! ```text
//! {"signal":"faults","unit":18,"job":1,"result":0,"parts":[]}
//! {"signal":"faults","unit":18,"job":1,"result":0,"parts":[[8,16,8,88,2,39,158,36],[4,33,41,244,0,0,0,0]]}
//! ```
//!
//! A part is the length of the unit's message and what follows its first byte (F1, to
//! the tester). The parts of a long answer are numbered (ISO 15765-2). The answers
//! are KWP2000's: `58 n`, then number (2) and status (1) of each fault; `54` cleared;
//! `7F .. ..` no, `7F .. 78` wait.

use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use livi_ui_model::settings::faults::{self, Ask, Cleared, Fault, Found, UNITS};
use serde_json::Value;

const READ: u8 = 1;
const CLEAR: u8 = 2;
/// How long the MCU may take to say whether the request is on the bus.
const MCU_ANSWERS: Duration = Duration::from_secs(3);
/// How long a unit may take for its answer, for each next part, and if it asks for time.
const UNIT_ANSWERS: Duration = Duration::from_millis(1500);
const UNIT_WAITS: Duration = Duration::from_secs(6);
/// The MCU's bus controller tries a message once; on a busy bus one can be lost, ours or its go-on.
const TRIES: usize = 3;
/// A unit that says it is busy did nothing with the request: it is asked again after this, at most so often.
const BUSY_WAIT: Duration = Duration::from_millis(400);
const BUSY_TRIES: usize = 5;
/// From a unit's yes to reading it again.
const AFTER_CLEARING: Duration = Duration::from_secs(1);
/// No unit is waited for longer than this, whatever it says.
const LONGEST: Duration = Duration::from_secs(20);

/// The line above of an MCU that can ask the car.
pub fn fitted(line: &Value) -> bool {
    line["minor"].as_u64().is_some_and(|minor| minor >= 2)
}

/// One listener line.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    unit: u8,
    job: u8,
    result: u8,
    parts: Vec<[u8; 8]>,
}

impl Line {
    /// `None` for any other line; `Some(None)` for one that is not whole.
    pub fn read(line: &Value) -> Option<Option<Self>> {
        if line["signal"] != "faults" {
            return None;
        }
        let byte = |v: &Value| v.as_u64().and_then(|v| u8::try_from(v).ok());
        let part = |v: &Value| v.as_array()?.iter().map(byte).collect::<Option<Vec<_>>>()?.try_into().ok();
        let read = || {
            Some(Self {
                unit: byte(&line["unit"])?,
                job: byte(&line["job"])?,
                result: byte(&line["result"])?,
                parts: line["parts"].as_array()?.iter().map(part).collect::<Option<_>>()?,
            })
        };
        Some(read())
    }
}

/// An answer in the making.
#[derive(Default)]
struct Answer {
    size: usize,
    bytes: Vec<u8>,
    next: u8,
}

#[derive(Debug, PartialEq)]
enum Step {
    More,
    Whole(Vec<u8>),
    /// A part is missing, or it is nothing of the kind.
    Broken,
}

impl Answer {
    fn add(&mut self, part: &[u8; 8]) -> Step {
        // (the length counts the byte before these)
        let size = usize::from(part[0]).clamp(1, 8);
        let (kind, data) = (part[1] >> 4, &part[1..size]);
        match kind {
            _ if data.is_empty() => Step::Broken,
            0 => match usize::from(data[0]) {
                n if n >= 1 && n < data.len() => Step::Whole(data[1..=n].to_vec()),
                _ => Step::Broken,
            },
            1 if data.len() > 2 => {
                let size = usize::from(data[0] & 0x0f) << 8 | usize::from(data[1]);
                *self = Self { size, bytes: data[2..].to_vec(), next: 1 };
                if size > self.bytes.len() { Step::More } else { Step::Broken }
            }
            2 if self.size > 0 && data[0] & 0x0f == self.next => {
                self.next = (self.next + 1) & 0x0f;
                self.bytes.extend(&data[1..]);
                if self.bytes.len() < self.size {
                    return Step::More;
                }
                self.bytes.truncate(self.size);
                self.size = 0;
                Step::Whole(std::mem::take(&mut self.bytes))
            }
            _ => Step::Broken,
        }
    }
}

/// The faults in a whole answer to the reading, if it is one.
fn codes(answer: &[u8]) -> Option<Vec<Fault>> {
    let [0x58, n, list @ ..] = answer else { return None };
    let fault = |f: &[u8]| Fault { code: u16::from_be_bytes([f[0], f[1]]), status: f[2] };
    (list.len() == usize::from(*n) * 3).then(|| list.chunks_exact(3).map(fault).collect())
}

/// What became of one request.
#[derive(Debug, PartialEq)]
enum Outcome {
    Answer(Vec<u8>),
    /// Nothing came back.
    Silence,
    Broken,
    /// It is no use to ask any other unit now.
    Stop(&'static str),
}

/// Sends the request; the arguments after `--fault-codes`.
type Send<'a> = &'a mut dyn FnMut(u8, u8) -> bool;

/// One request and its answer.
fn ask(unit: u8, job: u8, send: Send, lines: &Receiver<Line>) -> Outcome {
    while lines.try_recv().is_ok() {}
    if !send(unit, job) {
        return Outcome::Stop("The MCU cannot be asked");
    }
    let begun = Instant::now();
    let (mut sent, mut answer, mut until) = (false, Answer::default(), begun + MCU_ANSWERS);
    loop {
        let line = match lines.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(line) => line,
            Err(RecvTimeoutError::Timeout) if !sent => return Outcome::Stop("The MCU does not answer"),
            Err(RecvTimeoutError::Timeout) if answer.size > 0 => return Outcome::Broken,
            Err(_) => return Outcome::Silence,
        };
        if (line.unit, line.job) != (unit, job) {
            continue;
        }
        match line.result {
            0 => {}
            1 => return Outcome::Broken,
            2 => return Outcome::Stop("Turn the engine off, ignition on"),
            3 => return Outcome::Stop("Another tester is connected"),
            _ => return Outcome::Stop("The car's bus is not reached"),
        }
        if !sent {
            sent = true;
            until = Instant::now() + UNIT_ANSWERS;
        }
        for part in &line.parts {
            match answer.add(part) {
                Step::More => until = Instant::now() + UNIT_ANSWERS,
                Step::Broken => return Outcome::Broken,
                Step::Whole(bytes) if bytes.len() == 3 && bytes[0] == 0x7f && bytes[2] == 0x78 => until = Instant::now() + UNIT_WAITS,
                Step::Whole(bytes) => return Outcome::Answer(bytes),
            }
        }
        until = until.min(begun + LONGEST);
    }
}

/// Asks until there is an answer that settles it. Asking twice does no harm, clearing
/// neither: the list is the same after it. Every answer goes to the log as it came.
fn ask_again(at: usize, job: u8, send: Send, lines: &Receiver<Line>) -> Outcome {
    let (mut lost, mut busy) = (0, 0);
    loop {
        let answer = ask(UNITS[at].address, job, send, lines);
        println!("[ui] fault codes: {}, {}: {answer:02x?}", UNITS[at].name, if job == CLEAR { "clear" } else { "read" });
        match &answer {
            Outcome::Silence | Outcome::Broken if lost + 1 < TRIES => lost += 1,
            Outcome::Answer(a) if a.len() == 3 && a[0] == 0x7f && a[2] == 0x21 && busy + 1 < BUSY_TRIES => {
                busy += 1;
                std::thread::sleep(BUSY_WAIT);
            }
            _ => return answer,
        }
    }
}

/// Clears one unit, reads it again and says on its page what became of it. Whether it
/// has none left. What the page lists is what the unit has now, whatever it said.
fn clear(at: usize, send: Send, lines: &Receiver<Line>) -> Result<bool, &'static str> {
    let said = match ask_again(at, CLEAR, send, lines) {
        Outcome::Stop(why) => return Err(why),
        Outcome::Answer(a) if a.first() == Some(&0x54) => None,
        Outcome::Answer(a) if a.len() == 3 && a[0] == 0x7f => Some(Cleared::Refused(a[2])),
        Outcome::Answer(_) | Outcome::Broken => Some(Cleared::Unclear),
        Outcome::Silence => Some(Cleared::NoAnswer),
    };
    if said.is_none() {
        std::thread::sleep(AFTER_CLEARING);
    }
    let read = read(at, send, lines);
    let left = match faults::get(at) {
        Found::Codes(codes) if read.is_ok() => Some(codes.iter().map(|f| f.code).collect::<Vec<_>>()),
        _ => None,
    };
    let what = match (said, left) {
        (None, Some(left)) => Cleared::Done(left),
        (None, None) => Cleared::NotReadAgain,
        // (its yes was lost, or it is not in the form that is known)
        (Some(Cleared::NoAnswer | Cleared::Unclear), Some(left)) if left.is_empty() => Cleared::Done(left),
        (Some(no), _) => no,
    };
    println!("[ui] fault codes: {}: clearing: {what:x?}", UNITS[at].name);
    let gone = matches!(&what, Cleared::Done(left) if left.is_empty());
    faults::cleared(at, what);
    read.map(|()| gone)
}

/// Reads one unit's list into the page. Whether to go on.
fn read(at: usize, send: Send, lines: &Receiver<Line>) -> Result<(), &'static str> {
    let found = match ask_again(at, READ, send, lines) {
        Outcome::Answer(answer) => codes(&answer).map_or(Found::Unreadable, Found::Codes),
        Outcome::Broken => Found::Unreadable,
        Outcome::Silence => Found::NoAnswer,
        Outcome::Stop(why) => return Err(why),
    };
    println!("[ui] fault codes: {}: {found:x?}", UNITS[at].name);
    faults::found(at, found);
    Ok(())
}

/// All that was asked for, and what to say of it in the end. `redraw`: the page has changed.
fn run(what: Ask, send: Send, lines: &Receiver<Line>, redraw: &dyn Fn()) -> Result<Option<String>, &'static str> {
    if what == Ask::Read {
        for (at, unit) in UNITS.iter().enumerate() {
            faults::say(format!("Reading {} of {}: {}", at + 1, UNITS.len(), unit.name));
            redraw();
            read(at, send, lines)?;
        }
        return Ok(None);
    }
    let which = match what {
        Ask::Clear(at) => vec![at],
        _ => faults::clearable(),
    };
    let (all, mut gone) = (which.len(), 0);
    for at in which {
        faults::say(format!("Clearing: {}", UNITS[at].name));
        redraw();
        gone += usize::from(clear(at, send, lines)?);
    }
    Ok(Some(match (gone, all) {
        (1, 1) => "Cleared".into(),
        (0, 1) => "Not cleared: see the unit".into(),
        (gone, all) if gone == all => format!("All {all} units cleared"),
        (gone, all) => format!("{gone} of {all} units cleared"),
    }))
}

/// The one that asks. The lines of the listener go to it while it does.
#[derive(Default)]
pub struct Asker {
    lines: Option<Sender<Line>>,
}

impl Asker {
    pub fn hear(&self, line: Line) {
        if let Some(lines) = &self.lines {
            let _ = lines.send(line);
        }
    }

    /// Starts it, unless one is still at work.
    pub fn start(&mut self, what: Ask, redraw: impl Fn() + std::marker::Send + 'static) {
        if !faults::begin("Asking the car") {
            return;
        }
        let (tx, lines) = channel();
        self.lines = Some(tx);
        let work = move || {
            let result = run(what, &mut send, &lines, &redraw);
            faults::end(match &result {
                Ok(say) => say.as_deref(),
                Err(why) => Some(why),
            });
            redraw();
        };
        if let Err(e) = std::thread::Builder::new().name("fault-codes".into()).spawn(work) {
            println!("[ui] fault codes: {e}");
            faults::end(Some("Not started"));
        }
    }
}

fn send(unit: u8, job: u8) -> bool {
    let tool = std::env::var_os("OPENP2000_MCU_READY").unwrap_or_else(|| livi_ui_model::settings::car_setting::TOOL.into());
    let job = if job == CLEAR { "clear" } else { "read" };
    let status = Command::new(tool)
        .args(["--fault-codes", job, "--unit", &format!("{unit:02x}"), "--send"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => true,
        other => {
            println!("[ui] fault codes: asking the MCU: {other:?}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn part(hex: &str) -> [u8; 8] {
        let mut out = [0; 8];
        for (i, to) in out.iter_mut().enumerate().take(hex.len() / 2) {
            *to = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
        }
        out
    }

    fn line(unit: u8, job: u8, result: u8, parts: &[&str]) -> Line {
        Line { unit, job, result, parts: parts.iter().map(|p| part(p)).collect() }
    }

    #[test]
    fn what_is_a_line() {
        let good = json!({"signal": "faults", "unit": 18, "job": 1, "result": 0, "parts": [[8, 16, 8, 88, 2, 39, 158, 36]]});
        assert_eq!(Line::read(&good), Some(Some(line(0x12, 1, 0, &["0810085802279e24"]))));
        assert_eq!(Line::read(&json!({"signal": "can"})), None);
        for (key, odd) in [("unit", json!(256)), ("parts", json!([[1, 2]])), ("parts", json!(null)), ("result", json!(-1)), ("parts", json!([[8, 16, 8, 88, 2, 39, 158, 300]]))] {
            let mut bad = good.clone();
            bad[key] = odd;
            assert_eq!(Line::read(&bad), Some(None), "{bad}");
        }
        assert!(fitted(&json!({"minor": 2})) && !fitted(&json!({"minor": 1})) && !fitted(&json!({})));
    }

    #[test]
    fn the_parts_are_put_together() {
        let put = |parts: &[&str]| {
            let mut answer = Answer::default();
            parts.iter().map(|p| answer.add(&part(p))).last().unwrap()
        };
        assert_eq!(put(&["04025800"]), Step::Whole(vec![0x58, 0]));
        assert_eq!(put(&["0802580000000000"]), Step::Whole(vec![0x58, 0]), "filled up");
        // (the recorded answer of a footwell module, 36 bytes)
        let long = ["0810247008010000", "0821000000000000", "0822000000000000", "0823000000000000", "08240000fa000000", "0825000000fa0000", "0826faffffffffff"];
        let Step::Whole(bytes) = put(&long) else { panic!() };
        assert_eq!((bytes.len(), bytes[0], bytes[35]), (36, 0x70, 0xfa));
        assert_eq!(put(&long[..6]), Step::More);
        for bad in [&["0205"][..], &["04055801"], &["0400"], &["01"], &["00"], &["0821000000000000"], &["0810085802279e24", "0822000000000000"], &["0830000000000000"], &["0810035800000000"]] {
            assert_eq!(put(bad), Step::Broken, "{bad:?}");
        }
        // 255 of a kind: the numbers go round
        let mut answer = Answer::default();
        assert_eq!(answer.add(&part("0810ff5854010203")), Step::More);
        let last = (1..=42).map(|n: u8| answer.add(&[8, 0x20 | n & 15, n, n, n, n, n, n])).last();
        assert!(matches!(last, Some(Step::Whole(b)) if b.len() == 255));
    }

    #[test]
    fn what_the_faults_are() {
        assert_eq!(codes(&[0x58, 0]), Some(Vec::new()));
        assert_eq!(codes(&[0x58, 2, 0x27, 0x9e, 0x24, 0, 0x1a, 0x60]), Some(vec![Fault { code: 0x279e, status: 0x24 }, Fault { code: 0x1a, status: 0x60 }]));
        for bad in [&[0x58][..], &[], &[0x58, 1, 2, 3], &[0x58, 0, 1], &[0x7f, 0x18, 0x11], &[0x54]] {
            assert_eq!(codes(bad), None, "{bad:x?}");
        }
    }

    /// One request against lines that are there as soon as it is sent.
    fn asked(answers: &[Line]) -> Outcome {
        let (tx, rx) = channel();
        tx.send(line(0x12, READ, 0, &["04025800"])).unwrap(); // (left from before)
        ask(0x12, READ, &mut |_, _| answers.iter().all(|l| tx.send(l.clone()).is_ok()), &rx)
    }

    #[test]
    fn a_unit_is_asked() {
        let sent = || line(0x12, READ, 0, &[]);
        assert_eq!(asked(&[sent(), line(0x29, READ, 0, &["04025801"]), line(0x12, READ, 0, &["04025800"])]), Outcome::Answer(vec![0x58, 0]), "another's is not its own");
        assert_eq!(asked(&[sent(), line(0x12, READ, 0, &["05037f1878", "04025800"])]), Outcome::Answer(vec![0x58, 0]), "it asked for time");
        assert_eq!(asked(&[sent(), line(0x12, READ, 0, &["05037f1811"])]), Outcome::Answer(vec![0x7f, 0x18, 0x11]));
        assert_eq!(asked(&[line(0x12, READ, 3, &[])]), Outcome::Stop("Another tester is connected"));
        assert_eq!(asked(&[line(0x12, READ, 2, &[])]), Outcome::Stop("Turn the engine off, ignition on"));
        assert_eq!(asked(&[sent()]), Outcome::Silence);
        assert_eq!(asked(&[sent(), line(0x12, READ, 0, &["0810085802279e24"])]), Outcome::Broken, "the rest never came");
    }

    /// The one test that touches the process's state.
    #[test]
    fn reading_and_clearing() {
        use std::cell::RefCell;
        let (tx, rx) = channel();
        // the car, by address: codes, and what it says to clearing, one after the other
        type Unit = (Vec<&'static str>, Vec<&'static str>);
        let car = RefCell::new((
            std::collections::BTreeMap::<u8, Unit>::from([
                (0x01, (vec!["0705580193f024"], vec![])),
                (0x40, (vec!["05037f1811"], vec![])),
                (0x00, (vec!["0810085802279e24", "052129f4a0"], vec!["", "030154"])), // (lost once; one comes back)
                (0x60, (vec!["04025800"], vec![])),
                (0x72, (vec!["0705580193f024"], vec!["05037f1421", "05037f1421", "030154"])),
                (0x78, (vec!["0705580193f064"], vec!["05037f1422"])),
            ]),
            Vec::new(),
        ));
        let mut send = |unit: u8, job: u8| {
            let mut car = car.borrow_mut();
            car.1.push((unit, job));
            tx.send(line(unit, job, 0, &[])).unwrap();
            let Some((codes, says)) = car.0.get_mut(&unit) else { return true };
            let parts = if job == READ {
                codes.clone()
            } else if says.is_empty() {
                Vec::new()
            } else {
                let said = says.remove(0);
                if said == "030154" {
                    *codes = vec![if unit == 0 { "07055801279e64" } else { "04025800" }];
                }
                vec![said]
            };
            parts.iter().all(|p| p.is_empty() || tx.send(line(unit, job, 0, &[p])).is_ok())
        };
        assert!(!faults::begin("no"), "not without an MCU that can");
        faults::set_fitted(true);
        assert!(faults::begin("Asking the car") && !faults::begin("twice"));
        let drawn = std::cell::Cell::new(0);
        let redraw = || drawn.set(drawn.get() + 1);
        // (only some units, or the silent ones take their time)
        for at in [0, 1, 2, 3, 4, 5] {
            read(at, &mut send, &rx).unwrap();
        }
        let fault = |code, status| Fault { code, status };
        assert_eq!(faults::get(2), Found::Codes(vec![fault(0x279e, 0x24), fault(0x29f4, 0xa0)]));
        assert_eq!((faults::get(1), faults::get(3), faults::get(6)), (Found::Unreadable, Found::Codes(Vec::new()), Found::NotRead));
        // the first request is lost on the bus, then the go-on: the third one brings the list
        let tried = std::cell::Cell::new(0);
        let mut lossy = |unit: u8, job: u8| {
            tried.set(tried.get() + 1);
            tx.send(line(unit, job, 0, &[])).unwrap();
            match tried.get() {
                1 => true,
                2 => tx.send(line(unit, job, 0, &["0810085802279e24"])).is_ok(),
                _ => tx.send(line(unit, job, 0, &["04025800"])).is_ok(),
            }
        };
        read(3, &mut lossy, &rx).unwrap();
        assert_eq!((faults::get(3), tried.get()), (Found::Codes(Vec::new()), 3));
        faults::end(None);
        assert_eq!(faults::value()["status"], "5 faults, 5 units answered");
        car.borrow_mut().1.clear();
        let said = run(Ask::ClearAll, &mut send, &rx, &redraw).unwrap();
        let (c, r) = (CLEAR, READ);
        assert_eq!(car.borrow().1, [(0, c), (0, c), (0, r), (0x72, c), (0x72, c), (0x72, c), (0x72, r), (0x78, c), (0x78, r)], "only what has faults and may be cleared: again if lost or busy, not after a no");
        assert_eq!((faults::get(2), drawn.get()), (Found::Codes(vec![fault(0x279e, 0x64)]), 3), "one came back");
        assert_eq!([2, 4, 5, 0].map(faults::last_cleared), [Some(Cleared::Done(vec![0x279e])), Some(Cleared::Done(vec![])), Some(Cleared::Refused(0x22)), None]);
        assert_eq!(said.as_deref(), Some("1 of 3 units cleared"));
        assert_eq!(run(Ask::Clear(5), &mut send, &rx, &redraw).unwrap().as_deref(), Some("Not cleared: see the unit"));
        assert_eq!(faults::last_cleared(5), Some(Cleared::NoAnswer), "it says nothing any more");
        faults::set_fitted(false);
    }
}
