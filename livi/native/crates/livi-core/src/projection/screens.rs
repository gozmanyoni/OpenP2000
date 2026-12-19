// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use super::*;

impl Projection {
    pub(super) fn front_main(&self) -> Front {
        if self.reverse_camera() {
            return Front::Camera;
        }
        let wants = if self.attention.is_some() {
            Front::Projection
        } else {
            self.wants.main
        };
        match wants {
            Front::Projection if self.active().is_some_and(|s| s.video) => Front::Projection,
            Front::Projection => Front::Livi,
            other => other,
        }
    }

    pub(super) fn asked(&mut self, asked: PerScreen<Front>) {
        let before = self.wants.main;
        let last = std::mem::replace(&mut self.asked, asked);
        let camera = self.reverse_camera();
        for screen in [Screen::Main, Screen::Cluster, Screen::Aux] {
            if asked.get(screen) != last.get(screen) && !(camera && screen == Screen::Main) {
                *self.wants.get_mut(screen) = *asked.get(screen);
            }
        }
        if !camera && asked.main != last.main && asked.main != Front::Projection {
            self.attention = None;
        }
        let cluster_on = shows_cluster(&self.wants);
        if cluster_on != self.cluster_on {
            self.cluster_on = cluster_on;
            self.cp.send(CpCmd::ClusterActive(cluster_on));
            self.aa.send(AaCmd::ClusterActive(cluster_on));
        }
        if self.wants.main == Front::Projection && before != Front::Projection {
            if self.attention.is_none() && self.config_seen.car_play_home_on_show {
                self.to_active(Do::Home);
            }
            self.keyframe();
        }
        self.publish();
    }

    pub(super) fn reverse_camera(&self) -> bool {
        let cfg = &self.config_seen;
        self.reversing
            && self.camera_found
            && cfg.auto_switch_on_reverse
            && cfg.camera.main
            && !cfg.camera_id.is_empty()
    }

    pub(super) fn camera_found(&mut self, found: bool) {
        let before = self.reverse_camera();
        self.camera_found = found;
        self.camera_follows(before);
    }

    pub(super) fn camera_follows(&mut self, before: bool) {
        let now = self.reverse_camera();
        if now != before {
            println!(
                "[core] reversing camera {}",
                if now { "in front" } else { "gone" }
            );
            self.publish();
        }
    }

    pub(super) fn attend(&mut self, kind: Attention, active: bool) {
        if active {
            if self.front_main() == Front::Projection {
                if let Some((armed, _)) = self.attention.as_mut() {
                    *armed = kind;
                }
                return;
            }
            self.attention = Some((kind, self.wants.main));
        } else {
            match self.attention {
                Some((armed, back)) if armed == kind => {
                    self.attention = None;
                    self.wants.main = back;
                }
                _ => return,
            }
        }
        self.publish();
    }

    pub(super) fn host_ui(&mut self) {
        self.attention = None;
        if self.wants.main == Front::Projection {
            self.wants.main = Front::Livi;
        }
        self.publish();
    }

    pub(super) fn open_navigation(&mut self) {
        // UI commands and the wants watch are independent channels. Record the
        // same intent in both places so a delayed watch update cannot send Home
        // after the maps request and replace the requested navigation screen.
        self.attention = None;
        self.wants.main = Front::Projection;
        self.asked.main = Front::Projection;
        self.publish();
        self.keyframe();
        self.open_app("maps:");
    }

    pub(super) fn keyframe(&self) {
        self.to_active(Do::Keyframe);
    }

    /// OpenP2000: the main player wants a keyframe to skip a backlog (catch-up). The line says
    /// when the host passed the ask on (`asked_ms`, its boot clock), how long until core read it
    /// (`read`) and until this loop took it up; a CarPlay stack gets it with the time it was
    /// passed on, to say how long it waited there.
    pub(super) fn catch_up_keyframe(&self, asked_ms: Option<u64>, read: std::time::Instant) {
        println!("{}", catch_up_line(asked_ms, boot_ms(), read.elapsed()));
        match self.active().map(|s| s.link) {
            Some(Link::Cp(id)) => self.cp.stack(
                id,
                StackCmd::CatchUpKeyframe {
                    passed: std::time::Instant::now(),
                },
            ),
            _ => self.keyframe(),
        }
    }
}

/// OpenP2000: the hops of a media host answer taken up now, for core's line: when the host
/// passed it on (`sent_ms`, its boot clock), how long until core read it and until it was taken
/// up after the read (`read`).
pub(super) fn hops(sent_ms: Option<u64>, read: std::time::Instant) -> String {
    hops_text(sent_ms, boot_ms(), read.elapsed())
}

/// OpenP2000: core's line for a catch-up ask: the host's boot clock at the ask (`asked_ms`),
/// core's now (`now_ms`), and how long ago core read it (`since_read`).
fn catch_up_line(asked_ms: Option<u64>, now_ms: Option<u64>, since_read: Duration) -> String {
    let path = hops_text(asked_ms, now_ms, since_read);
    format!("[core] main video: the player asks for a keyframe (catch-up){path}")
}

fn hops_text(asked_ms: Option<u64>, now_ms: Option<u64>, since_read: Duration) -> String {
    let since_read = since_read.as_millis() as u64;
    match (asked_ms, now_ms) {
        (Some(asked), Some(now)) => {
            let total = now.saturating_sub(asked);
            format!(
                "; the host passed it on at uptime {}.{:03}, core read it {} ms later and took it up {since_read} ms after the read",
                asked / 1000,
                asked % 1000,
                total.saturating_sub(since_read)
            )
        }
        _ => format!("; taken up {since_read} ms after core read it"),
    }
}

/// OpenP2000: the boot clock (`[uptime N]` in the log) in ms.
fn boot_ms() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let clock = libc::CLOCK_BOOTTIME;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let clock = libc::CLOCK_MONOTONIC;
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: clock_gettime only writes the timespec it is given.
    if unsafe { libc::clock_gettime(clock, &mut ts) } != 0 {
        return None;
    }
    Some(u64::try_from(ts.tv_sec).ok()? * 1000 + u64::try_from(ts.tv_nsec).ok()? / 1_000_000)
}

#[cfg(test)]
mod catch_up_tests {
    use super::*;

    #[test]
    fn the_catch_up_line_has_each_hop() {
        assert_eq!(
            catch_up_line(Some(22_717), Some(25_469), Duration::from_millis(400)),
            "[core] main video: the player asks for a keyframe (catch-up); the host passed it on at uptime 22.717, core read it 2352 ms later and took it up 400 ms after the read"
        );
        assert_eq!(
            catch_up_line(None, Some(25_469), Duration::from_millis(3)),
            "[core] main video: the player asks for a keyframe (catch-up); taken up 3 ms after core read it"
        );
        assert!(boot_ms().is_some());
        // The same hops for the host's "screen started" (run20: said at 21.560, taken at 27.932)
        assert_eq!(
            hops_text(Some(21_560), Some(27_932), Duration::from_millis(10)),
            "; the host passed it on at uptime 21.560, core read it 6362 ms later and took it up 10 ms after the read"
        );
        assert!(hops(None, std::time::Instant::now()).starts_with("; taken up "));
    }
}
