// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: a button of the car opens something on the phone: its home screen or an app.

use livi_core_proto::message::PhoneApp;
use livi_core_proto::state::Front;

use super::call::Now;
use super::{Do, Link, Projection};

impl Projection {
    /// The phone's picture is to be in front.
    pub(super) fn come_forward(&mut self) {
        // UI commands and the wants watch are independent channels. Record the
        // same intent in both places so a delayed watch update cannot send Home
        // after the request and replace the screen that was asked for.
        self.attention = None;
        self.wants.main = Front::Projection;
        self.asked.main = Front::Projection;
        self.publish();
        self.keyframe();
    }

    /// Not while a call rings: what the phone makes of it then is not known, and the driver is
    /// to answer. Not below the reverse camera either.
    pub(super) fn open_on_phone(&mut self, app: PhoneApp) {
        let phone = self.active().filter(|s| !matches!(s.link, Link::Ap(_)));
        let why_not = match phone.map(|s| s.call.said) {
            None => Some("no phone"),
            Some(Now::Rings) => Some("a call rings"),
            Some(_) if self.reverse_camera() => Some("the camera is up"),
            Some(_) => None,
        };
        println!("[core] open on the phone: {app:?}{}", why_not.map(|w| format!(", not now: {w}")).unwrap_or_default());
        if why_not.is_some() {
            return;
        }
        self.come_forward();
        // (the names are those of LIVI's `/projection/<app>` pages, see api_doc.rs)
        match app {
            PhoneApp::Home => self.to_active(Do::Home),
            PhoneApp::Maps => self.open_app("maps:"),
            PhoneApp::Phone => self.open_app("mobilephone:"),
            PhoneApp::Music => self.open_app("music:"),
        }
    }
}
