// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Volume ramps that leave no controller behind.
//!
//! `volume` takes its per-sample path, a `gdouble` gain for every sample
//! from the controller (C code: ORC has no vector form for doubles), for
//! every buffer while any control binding is attached to its `volume`
//! property, whether that binding is disabled or not; a disabled binding
//! also keeps feeding the last ramp's end value, so a later direct setting
//! other than 1.0 is not heard. The binding is therefore attached only for
//! a ramp and removed when the ramp has ended, and a direct setting removes
//! it at once. Between ramps the element runs its plain (vectorised) gain,
//! or nothing at all at unity.

use gstreamer as gst;
use gstreamer_controller as gst_controller;
use gstreamer_controller::prelude::*;

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

const NO_RAMP: u64 = u64::MAX;

/// Whether a buffer starting at `pts` lies wholly after a ramp ending at
/// `end_ns` (`NO_RAMP`: none), so the ramp's end value can stand as a plain
/// property from it on.
fn ramp_over(end_ns: u64, pts: Option<gst::ClockTime>) -> bool {
    end_ns != NO_RAMP && pts.is_some_and(|pts| pts.nseconds() >= end_ns)
}

pub(super) struct Fader {
    element: gst::Object,
    property: &'static str,
    curve: gst_controller::InterpolationControlSource,
    binding: gst::ControlBinding,
    /// End of the ramp in progress (the stream time the controller works
    /// in), `NO_RAMP` when none. Read on every buffer without the lock.
    end_ns: AtomicU64,
    /// Serialises attaching and removing the binding between the thread that
    /// sets the volume and the streaming thread.
    target: Mutex<f64>,
}

impl Fader {
    pub(super) fn new(element: &impl IsA<gst::Object>, property: &'static str) -> Self {
        let curve = gst_controller::InterpolationControlSource::new();
        curve.set_mode(gst_controller::InterpolationMode::Linear);
        let binding =
            gst_controller::DirectControlBinding::new_absolute(element, property, &curve).upcast();
        Self {
            element: element.clone().upcast(),
            property,
            curve,
            binding,
            end_ns: AtomicU64::new(NO_RAMP),
            target: Mutex::new(0.0),
        }
    }

    fn attached(&self) -> bool {
        self.element.control_binding(self.property).is_some()
    }

    fn detach(&self, target: f64) {
        self.end_ns.store(NO_RAMP, Ordering::Release);
        if self.attached() {
            let _ = self.element.remove_control_binding(&self.binding);
        }
        self.element.set_property(self.property, target);
    }

    /// The level now, without a ramp.
    pub(super) fn set(&self, level: f64) {
        let _guard = self.target.lock().unwrap_or_else(|e| e.into_inner());
        self.detach(level);
    }

    /// A linear ramp from the present level to `level`, from `now` for
    /// `ms` milliseconds (`now` in the element's stream time).
    pub(super) fn ramp(&self, now: gst::ClockTime, level: f64, ms: u64) {
        let mut target = self.target.lock().unwrap_or_else(|e| e.into_inner());
        let from = self.element.property::<f64>(self.property);
        let end = now + gst::ClockTime::from_mseconds(ms);
        self.curve.unset_all();
        self.curve.set(now, from);
        self.curve.set(end, level);
        *target = level;
        if !self.attached() && self.element.add_control_binding(&self.binding).is_err() {
            drop(target);
            self.set(level);
            return;
        }
        self.end_ns.store(end.nseconds(), Ordering::Release);
    }

    /// Call for every buffer before the element processes it: removes the
    /// binding once the buffer starts after the ramp's end.
    pub(super) fn before_buffer(&self, pts: Option<gst::ClockTime>) {
        if !ramp_over(self.end_ns.load(Ordering::Acquire), pts) {
            return;
        }
        let target = self.target.lock().unwrap_or_else(|e| e.into_inner());
        // A new ramp may have started since the check.
        if ramp_over(self.end_ns.load(Ordering::Acquire), pts) {
            self.detach(*target);
        }
    }

    #[cfg(test)]
    fn ramping(&self) -> bool {
        self.attached() && self.end_ns.load(Ordering::Acquire) != NO_RAMP
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gst::glib;
    use gst::subclass::prelude::*;

    const MS: u64 = 1_000_000;

    /// A bare object with one controllable `gdouble` property, standing in
    /// for `volume` (not in the core plugin the tests can rely on).
    mod knob {
        use super::*;
        use std::sync::OnceLock;

        #[derive(Default)]
        pub struct Imp(Mutex<f64>);

        #[glib::object_subclass]
        impl ObjectSubclass for Imp {
            const NAME: &'static str = "LiviTestKnob";
            type Type = Knob;
            type ParentType = gst::Object;
        }

        impl ObjectImpl for Imp {
            fn properties() -> &'static [glib::ParamSpec] {
                static PROPS: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
                PROPS.get_or_init(|| {
                    vec![
                        glib::ParamSpecDouble::builder("level")
                            .maximum(10.0)
                            .flags(glib::ParamFlags::READWRITE | gst::PARAM_FLAG_CONTROLLABLE)
                            .build(),
                    ]
                })
            }

            fn set_property(&self, _id: usize, value: &glib::Value, _pspec: &glib::ParamSpec) {
                *self.0.lock().unwrap() = value.get().unwrap();
            }

            fn property(&self, _id: usize, _pspec: &glib::ParamSpec) -> glib::Value {
                self.0.lock().unwrap().to_value()
            }
        }

        impl GstObjectImpl for Imp {}

        glib::wrapper! {
            pub struct Knob(ObjectSubclass<Imp>) @extends gst::Object;
        }
    }

    fn fader() -> (knob::Knob, Fader) {
        crate::player::ensure_init();
        let knob: knob::Knob = glib::Object::new();
        knob.set_property("level", 1.0);
        let fader = Fader::new(&knob, "level");
        (knob, fader)
    }

    fn level(knob: &knob::Knob) -> f64 {
        knob.property::<f64>("level")
    }

    #[test]
    fn a_ramp_is_over_only_for_a_buffer_from_its_end_on() {
        assert!(!ramp_over(NO_RAMP, Some(gst::ClockTime::from_seconds(9))));
        assert!(!ramp_over(500 * MS, None));
        assert!(!ramp_over(
            500 * MS,
            Some(gst::ClockTime::from_mseconds(499))
        ));
        assert!(ramp_over(
            500 * MS,
            Some(gst::ClockTime::from_mseconds(500))
        ));
        assert!(ramp_over(
            500 * MS,
            Some(gst::ClockTime::from_mseconds(900))
        ));
    }

    #[test]
    fn the_controller_drives_a_ramp_and_is_gone_after_it() {
        let (knob, f) = fader();
        assert!(!f.attached(), "nothing attached before the first ramp");

        f.ramp(gst::ClockTime::from_seconds(1), 0.5, 400);
        assert!(f.ramping());
        knob.sync_values(gst::ClockTime::from_mseconds(1200))
            .unwrap();
        assert!(
            (level(&knob) - 0.75).abs() < 1e-9,
            "half way: {}",
            level(&knob)
        );
        f.before_buffer(Some(gst::ClockTime::from_mseconds(1200)));
        assert!(f.ramping(), "still within the ramp");

        f.before_buffer(Some(gst::ClockTime::from_mseconds(1400)));
        assert!(!f.attached(), "removed once a buffer starts at the end");
        assert_eq!(level(&knob), 0.5);
    }

    #[test]
    fn a_direct_setting_drops_a_running_ramp_and_is_kept() {
        let (knob, f) = fader();
        f.ramp(gst::ClockTime::from_seconds(1), 0.25, 300);
        f.set(0.9);
        assert!(!f.attached());
        assert_eq!(level(&knob), 0.9);
        // A late buffer of the old ramp changes nothing.
        f.before_buffer(Some(gst::ClockTime::from_seconds(5)));
        assert_eq!(level(&knob), 0.9);
        // Nothing left to sync the property back to the ramp.
        knob.sync_values(gst::ClockTime::from_seconds(6)).unwrap();
        assert_eq!(level(&knob), 0.9);
    }

    #[test]
    fn a_new_ramp_starts_where_the_level_is_and_replaces_the_old_end() {
        let (knob, f) = fader();
        f.ramp(gst::ClockTime::from_seconds(1), 0.0, 1000);
        knob.sync_values(gst::ClockTime::from_mseconds(1500))
            .unwrap();
        f.ramp(gst::ClockTime::from_mseconds(1500), 0.8, 100);
        assert_eq!(f.curve.count(), 2, "the first ramp's points are gone");
        knob.sync_values(gst::ClockTime::from_mseconds(1550))
            .unwrap();
        assert!(
            (level(&knob) - 0.65).abs() < 1e-9,
            "from 0.5 to 0.8: {}",
            level(&knob)
        );
        // The first ramp's end (2 s) no longer counts: over at 1.6 s.
        f.before_buffer(Some(gst::ClockTime::from_mseconds(1600)));
        assert!(!f.attached());
        assert_eq!(level(&knob), 0.8);
    }
}
