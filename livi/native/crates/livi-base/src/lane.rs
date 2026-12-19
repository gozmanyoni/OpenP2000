// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: lanes, a named OS thread with its own current-thread tokio runtime for the tasks
//! whose answers must not wait.
//!
//! On the car (speedtest13, 2026-12-20, one core) both workers of core's runtime sat in
//! multi-second polls at once during the CarPlay session start, and every other task waited:
//! the media host's first-picture message was read 7.3 s late, the phone's audio SETUP answer
//! 2.96 s late (the phone dropped that stream). A lane gives such a task (the CarPlay control
//! connection, the media host's socket) a thread of its own: the kernel schedules it beside the
//! workers, so busy workers no longer hold it back. Thread and process priorities are left as
//! they are. Tasks a lane task spawns run on the lane too. Messages to and from a lane go
//! through tokio channels, which keep their order across threads.
//!
//! `LIVI_LANES=0` turns lanes off (for a car A/B): [`spawn`] then spawns on the caller's
//! runtime as before. A lane lives as long as the process; its tasks end with their channels
//! and sockets, or with the process.

use std::future::Future;
use std::panic::Location;
use std::sync::{Mutex, OnceLock};

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

/// The CarPlay control connections (`livi-cp` stack) and what they spawn.
pub const CP: &str = "lane-cp";
/// The media host's socket: its accept loop, reader and writer.
pub const MEDIA: &str = "lane-media";

/// `LIVI_LANES`: on unless `0`.
pub fn switch(var: Option<&str>) -> bool {
    var.is_none_or(|v| v.trim() != "0")
}

/// Whether lanes are on (read once).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = switch(std::env::var("LIVI_LANES").ok().as_deref());
        if !on {
            println!("[core] lanes off (LIVI_LANES=0): protocol tasks share the workers");
        }
        on
    })
}

static LANES: Mutex<Vec<(&'static str, Handle)>> = Mutex::new(Vec::new());

/// The runtime of the lane `name`, started on first use; `None` with lanes off or when its
/// thread cannot start (then the caller's runtime is used).
pub fn handle(name: &'static str) -> Option<Handle> {
    if !on() {
        return None;
    }
    let mut lanes = LANES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, h)) = lanes.iter().find(|(n, _)| *n == name) {
        return Some(h.clone());
    }
    match start(name) {
        Ok(h) => {
            println!("[core] {name} started (own thread and runtime)");
            lanes.push((name, h.clone()));
            Some(h)
        }
        Err(e) => {
            eprintln!("[core] {name} not started, its tasks share the workers: {e}");
            None
        }
    }
}

/// A new lane: a thread named `name` that runs a current-thread runtime until the process ends.
pub fn start(name: &str) -> std::io::Result<Handle> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .thread_name(format!("{name}-b"))
        .build()?;
    let handle = rt.handle().clone();
    std::thread::Builder::new()
        .name(name.to_string())
        .spawn(move || rt.block_on(std::future::pending::<()>()))?;
    Ok(handle)
}

/// Spawns `task` on the lane `name` (traced for core's stall probe by the caller's site), or on
/// the caller's runtime when lanes are off.
#[track_caller]
pub fn spawn<F>(name: &'static str, task: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    let task = crate::poll_probe::traced(Location::caller(), task);
    match handle(name) {
        Some(lane) => lane.spawn(task),
        None => tokio::spawn(task),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn lanes_are_on_unless_switched_off() {
        assert!(switch(None));
        assert!(switch(Some("1")));
        assert!(switch(Some("")));
        assert!(!switch(Some("0")));
        assert!(!switch(Some(" 0\n")));
    }

    #[test]
    fn a_lane_answers_in_order_while_the_only_worker_is_held() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let lane = start("lane-test").unwrap();
        let (ask, mut asks) = tokio::sync::mpsc::unbounded_channel::<u32>();
        let (answer, mut answers) = tokio::sync::mpsc::unbounded_channel::<(u32, String)>();
        let (spawned, is_spawned) = std::sync::mpsc::channel();
        // spawned from a worker of the runtime, which then sits in one long poll, as on the car
        let held = rt.spawn(async move {
            lane.spawn(async move {
                while let Some(n) = asks.recv().await {
                    // a timer and a spawned task of the lane run on the lane too
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    let name = tokio::spawn(async {
                        std::thread::current().name().unwrap_or("").to_string()
                    })
                    .await
                    .unwrap();
                    let _ = answer.send((n, name));
                }
            });
            spawned.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(800));
        });
        is_spawned.recv().unwrap();
        let began = Instant::now();
        for n in 0..20 {
            ask.send(n).unwrap();
        }
        let mut got = Vec::new();
        while got.len() < 20 {
            let (n, name) = answers.blocking_recv().unwrap();
            assert_eq!(name, "lane-test");
            got.push(n);
        }
        let took = began.elapsed();
        assert_eq!(got, (0..20).collect::<Vec<_>>(), "answers keep the order");
        assert!(took < Duration::from_millis(500), "answered in {took:?}");
        assert!(!held.is_finished(), "the worker was still held");
        rt.block_on(held).unwrap();
    }

    #[test]
    fn a_tcp_stream_moves_onto_a_lane() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let lane = start("lane-tcp").unwrap();
        rt.block_on(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let client = tokio::spawn(async move {
                let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
                c.write_all(b"ping").await.unwrap();
                let mut back = [0u8; 4];
                c.read_exact(&mut back).await.unwrap();
                back
            });
            let (sock, _) = listener.accept().await.unwrap();
            let std = sock.into_std().unwrap();
            let echoed = lane.spawn(async move {
                let mut s = tokio::net::TcpStream::from_std(std).unwrap();
                let mut buf = [0u8; 4];
                s.read_exact(&mut buf).await.unwrap();
                s.write_all(&buf).await.unwrap();
            });
            echoed.await.unwrap();
            assert_eq!(&client.await.unwrap(), b"ping");
        });
    }
}
