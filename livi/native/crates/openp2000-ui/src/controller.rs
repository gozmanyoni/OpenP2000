// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! What the interface knows and does. Its methods are in the files of what they are for:
//! `navigation.rs` and `features/*/control.rs`.

use crate::*;

pub(crate) fn merge(into: &mut Value, patch: Value) {
    match patch {
        Value::Object(fields) => {
            if !into.is_object() {
                *into = json!({});
            }
            for (key, value) in fields {
                merge(&mut into[&key], value);
            }
        }
        value => *into = value,
    }
}

pub(crate) struct Controller {
    // Built on first use: the schema is only needed once Settings is opened.
    pub(crate) settings: std::cell::OnceCell<Settings>,
    pub(crate) route: Vec<usize>,
    /// The small panel: the focus and the scroll position of each page above the open one.
    pub(crate) trail: Vec<(i32, f32)>,
    /// `--check` only: the small panel's pages start on Back, without the Home stop, as the
    /// wide one's do, so that the same checks go through both. `small_order_checks` is without.
    pub(crate) from_back: bool,
    /// The route's length on the page a Home tile opened: Back there leads Home,
    /// not to the settings page above it.
    pub(crate) entry: usize,
    pub(crate) rows: Vec<Row>,
    pub(crate) state: Value,
    pub(crate) held: HashSet<String>,
    pub(crate) pressed: u64,
    pub(crate) released: u64,
    pub(crate) activations: u64,
    pub(crate) unavailable_actions: u64,
    /// `--core`, while connected: the settings pages show core's state and
    /// what the user changes goes to core (`core_state`).
    pub(crate) core: Option<livi_core_client::Client>,
    pub(crate) status: core_state::Status,
    pub(crate) artwork: artwork::Loader,
    /// A new session waits for its picture: the cover is not decoded for a
    /// page that is about to be covered (set by the `--core` loop).
    pub(crate) art_hold: bool,
    /// What the pass in progress spent its time on (frame log).
    pub(crate) detail: frame_log::Detail,
    /// The Media page's commands in order (`--check`), whether core got them or not.
    pub(crate) media_sent: Vec<MediaControl>,
    /// Restarts the whole unit (`/bin/p2000-restart`, `OPENP2000_RESTART`); none: core restarts.
    pub(crate) restart_tool: Option<PathBuf>,
    /// The first-start setup while it is open (`setup`), and what it shows
    /// about the Wi-Fi once a country has been chosen.
    pub(crate) setup: Option<setup::Flow>,
    pub(crate) setup_table: Vec<wifi_country::Country>,
    /// The step and list whose rows are drawn, and the rows.
    pub(crate) setup_rows: Option<(setup::Step, usize)>,
    /// What the MCU has said it can do, whether the driver accepted it or not.
    pub(crate) mcu: telemetry_setting::Mcu,
    /// Which one it is (`cardata::build`), empty until it speaks.
    pub(crate) mcu_build: String,
    /// It can also ask the car for its fault codes (`faults::fitted`).
    pub(crate) mcu_asks: bool,
    /// The build of the fault codes' rows that `settings` has, and what the driver asked for there.
    pub(crate) faults_built: (u32, &'static str),
    pub(crate) faults_ask: Option<faults_setting::Ask>,
    /// The drive recorder and its pages.
    pub(crate) drives: drives::Recorder,
    /// The gauges as a page (state.rs), and the car's clock.
    pub(crate) vehicle: vehicle::State,
    pub(crate) drive_pages: drives_ui::Pages,
    /// The setup was put off: it does not open again in this start.
    pub(crate) setup_later: bool,
    /// Settings > System > Setup's "Run again" was pushed (`first_setup::take`).
    pub(crate) setup_again: bool,
    /// A country chosen in this run of the setup, not yet applied.
    pub(crate) setup_chosen: Option<String>,
    /// The Wi-Fi switch's answer (`p2000-wifi-country apply`), from its thread.
    pub(crate) wifi_apply: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// The band the chosen country gets ("5 GHz"), for the Done step.
    pub(crate) setup_band: String,
    /// The clock as the top bar shows it, and the phone's last offset.
    pub(crate) clock: (String, Option<i32>),
    /// A phone's pairing request while it is shown (`pairing`), the page it
    /// covers, and the last request answered here (not shown again while
    /// core still has it open).
    pub(crate) pairing: Option<pairing::Prompt>,
    pub(crate) pairing_over: Option<Page>,
    pub(crate) pairing_answered: Option<u32>,
    /// Settings > Phones: the phone page open, the "Forget …?" shown, the
    /// focus to return to when it is cancelled, and the actions sent from
    /// the page (`--check` and tests read them; core gets them).
    pub(crate) phones: phones::Phones,
    pub(crate) forget: Option<phones::Confirm>,
    pub(crate) forget_focus: i32,
    pub(crate) phone_actions: Vec<Action>,
    /// The Media page's sources (`media`, `media_ui`).
    pub(crate) media: media_ui::Shown,
    /// The latest touch on the phone's picture, until the `--core` loop (or
    /// a check) takes it.
    pub(crate) phone_touch: Option<Input>,
    /// The touch panel's calibration while it is open, what a button on
    /// Settings > System > Touchscreen asked for, and a matrix the loop is to give
    /// its `Touch` (`Some(None)`: the default).
    pub(crate) calibration: Option<calibrate::Calibration>,
    pub(crate) touch_ask: Option<touch_panel::Ask>,
    /// Another car or other tyres were chosen; Home's picture is not changed yet.
    pub(crate) picture_new: bool,
    /// Another theme was chosen: to be shown.
    pub(crate) look_new: bool,
    /// Since when a wheel button's row waits for its press.
    pub(crate) learn_since: Option<std::time::Instant>,
    pub(crate) touch_matrix: Option<Option<[f64; 6]>>,
}

impl Controller {
    /// The state the settings pages show without a core (with core's
    /// defaults for what this UI itself acts on: `autoSwitchOnReverse`).
    /// `OPENP2000_DEMO=1` (`openp2000-window --demo`): without a core, a phone
    /// with a track and a USB stick, to see the pages with something on them.
    pub(crate) fn demo_state() -> Option<Value> {
        if std::env::var("OPENP2000_DEMO").as_deref() != Ok("1") {
            return None;
        }
        let mut state = Self::stand_alone_state();
        let ask = DEMO_PAIRING.load(std::sync::atomic::Ordering::Relaxed);
        let playing = !DEMO_PHONE_PAUSED.load(std::sync::atomic::Ordering::Relaxed);
        if ask > 0 {
            state["interaction"] = json!({"kind":"pairing","id":ask,"name":"Demo phone","mac":"AA:00:00:00:00:01","passkey":123456});
        }
        merge(&mut state, json!({
            "devices": [
                {"id":"aa:00:00:00:00:01","name":"Demo phone","protocol":"androidauto","status":"active","session":1,"bluetooth":true},
                {"id":"aa:00:00:00:00:02","name":"Second phone","protocol":"carplay","status":"offline"},
            ],
            "nowPlaying": {"title":"A Rather Long Title of a Song","artist":"The Artist","album":"The Album","playing":playing},
            "library": {"volumes":[{"kind":"removable","path":"/media/usb/MUSIC"}]},
            "system": {"utcOffsetMinutes":60},
        }));
        Some(state)
    }

    pub(crate) fn stand_alone_state() -> Value {
        json!({"config":{"bindings":{},"darkMode":true,"autoSwitchOnReverse":true,"carPlayName":"OpenP2000","androidAutoName":"OpenP2000","wirelessAaEnabled":true,"wirelessCpEnabled":true},"system":{},"devices":[]})
    }

    pub(crate) fn new() -> Self {
        Self {
            settings: std::cell::OnceCell::new(),
            route: vec![],
            trail: vec![],
            from_back: false,
            entry: 0,
            rows: vec![],
            state: Self::stand_alone_state(),
            core: None,
            status: core_state::Status::default(),
            artwork: artwork::Loader::default(),
            art_hold: false,
            detail: frame_log::Detail::default(),
            media_sent: Vec::new(),
            restart_tool: restart_tool(),
            setup: None,
            setup_table: Vec::new(),
            setup_rows: None,
            mcu: telemetry_setting::Mcu::Silent,
            mcu_build: String::new(),
            mcu_asks: false,
            faults_built: (0, ""),
            faults_ask: None,
            drives: drives::Recorder::default(),
            vehicle: vehicle::State::default(),
            drive_pages: drives_ui::Pages::default(),
            setup_later: false,
            setup_again: false,
            setup_chosen: None,
            wifi_apply: std::sync::Arc::default(),
            setup_band: String::new(),
            clock: (String::new(), None),
            pairing: None,
            pairing_over: None,
            pairing_answered: None,
            phones: phones::Phones,
            forget: None,
            forget_focus: 0,
            phone_actions: Vec::new(),
            media: media_ui::Shown::default(),
            phone_touch: None,
            calibration: None,
            touch_ask: None,
            picture_new: false,
            look_new: false,
            learn_since: None,
            touch_matrix: None,
            held: HashSet::new(),
            pressed: 0,
            released: 0,
            activations: 0,
            unavailable_actions: 0,
        }
    }

    pub(crate) fn settings(&self) -> &Settings {
        self.settings.get_or_init(|| Settings::new(schema()).with_facts(about_facts()))
    }

    pub(crate) fn change(&mut self, changes: impl IntoIterator<Item = Change>) {
        // The Car Setting page (vehicle settings file + MCU), not core's configuration.
        let changes = livi_ui_model::settings::car_setting::take(changes.into_iter().collect(), || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // The Equalizer page (the MCU's DSP): saved here, sent only when sending is enabled.
        let changes = livi_ui_model::settings::dsp_eq::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > Audio > Overall volume (the same chip), likewise.
        let changes = overall_volume::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > Car > Camera format: a file for the next start.
        let changes = camera_format::take(changes);
        // Its size and shape: the same file, and the running driver.
        let changes = camera_view::take(changes);
        // The microphone boost: a file the next call reads.
        let changes = mic_boost::take(changes);
        // Settings > Car > Music in reverse: a file; core hears of it in `tell_reverse_volume`.
        let changes = reverse_volume::take(changes);
        // Settings > Screen, brightness, contrast and saturation: a file and the display's registers.
        let (changes, colours) = picture::take(changes);
        if let Some(colours) = colours {
            show_picture(colours);
        }
        // Settings > Car > Telemetry: a file; core hears of it in `arrange_telemetry`.
        let changes = telemetry_setting::take(changes);
        if drives_setting::delete_asked() {
            self.drives.forget();
        }
        // Vehicle > Fault codes: the `--core` loop asks the car (`faults::Asker`).
        let (changes, ask) = faults_setting::take(changes);
        self.faults_ask = ask.or(self.faults_ask);
        // The Web interface switch (the unit's own file and service), likewise.
        let changes = livi_ui_model::settings::web_setting::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // OpenP2000 SSH access (p2000-ssh, or a fake one through OPENP2000_SSH_HELPER).
        let changes = livi_ui_model::settings::ssh_access::take(changes, || {
            if let Some(tx) = WAKE.lock().ok().and_then(|w| w.clone()) {
                let _ = tx.send(core_link::Msg::Redraw);
            }
        });
        // Settings > System > Setup's "Run again": this UI's, never core's.
        let (changes, again) = first_setup::take(changes);
        self.setup_again |= again;
        // Settings > Car > Home picture and Tyres: likewise; `settings_screen` shows it.
        let before = (car_picture::current(), tyres::current());
        let changes = tyres::take(car_picture::take(changes));
        if (car_picture::current(), tyres::current()) != before {
            self.picture_new = true;
        }
        // Settings > Screen > Theme: likewise.
        let before = look_setting::current();
        let changes = look_setting::take(changes);
        self.look_new |= look_setting::current() != before;
        // Settings > System > Touchscreen: likewise.
        let (changes, ask) = touch_panel::take(changes);
        self.touch_ask = ask.or(self.touch_ask);
        // What the P2000 keeps across a power-off (a file of its own; core still gets the change).
        livi_ui_model::settings::kept::observe(&changes);
        for change in changes {
            // Shown at once; with a core its answer follows as a state patch.
            if let Change::Config(patch) = &change {
                merge(&mut self.state["config"], patch.clone());
            }
            match (&self.core, change) {
                (Some(core), change) => core.act(core_state::action_for(change)),
                (None, Change::Config(_)) => {}
                (None, Change::Act(_) | Change::DongleOn(_)) => self.unavailable_actions += 1,
            }
        }
    }

    /// Takes core's state for the settings pages (or the stand-alone state
    /// when core is gone) and its status for the home page. Returns whether
    /// what the settings pages read has changed.
    pub(crate) fn follow_core_state(&mut self, ui: &AppWindow) -> bool {
        // The state is read where it lies (it carries the cover as a long
        // text), so the client is lent out of `self` while it is followed.
        let core = self.core.take();
        let t = std::time::Instant::now();
        let changed = match &core {
            Some(core) => self.follow(ui, Some(&core.mirror().json)),
            None => self.follow(ui, Self::demo_state().as_ref()),
        };
        self.core = core;
        self.detail.state_us += t.elapsed().as_micros() as u64;
        changed
    }

    /// `follow_core_state` for a given state (`None`: no core); the
    /// artwork check feeds it a state of its own.
    pub(crate) fn follow(&mut self, ui: &AppWindow, core_state: Option<&Value>) -> bool {
        let (state, status) = match core_state {
            Some(state) => (core_state::settings_state(state), core_state::Status::of(state)),
            None => (Self::stand_alone_state(), core_state::Status::default()),
        };
        if status != self.status {
            let title = Some(status.title.as_str()).filter(|t| !t.is_empty());
            ui.set_track_title(title.unwrap_or("No media playing").into());
            ui.set_artist(status.artist.as_str().into());
            ui.set_album(status.album.as_str().into());
            ui.set_playing(status.playing);
            ui.set_phone_name(phone_name(&status.session).into());
            let links = ui.global::<Links>();
            links.set_phone(!status.phone.is_empty());
            links.set_bluetooth(status.bluetooth);
            links.set_usb(status.usb);
            let old = &self.status;
            let album_changed = status.album != old.album || (status.album.is_empty() && status.artist != old.artist);
            // Decoded only when the cover itself changed (`artwork::Tracker`).
            let none = Value::Null;
            // With the cover thread (`--core`) a new cover is only asked for here.
            let t = std::time::Instant::now();
            let update = self.artwork.update(core_state.unwrap_or(&none), status.artwork, album_changed);
            Self::apply_cover(ui, update);
            self.detail.cover_us += t.elapsed().as_micros() as u64;
            self.status = status;
        }
        if let Some(state) = core_state {
            self.carplay_before_airplay(state);
        }
        self.follow_pairing(ui, core_state);
        let changed = state != self.state;
        if changed {
            self.state = state;
        }
        changed
    }

    /// Core's state has changed: draw the open settings page again if it
    /// shows any of it, keeping the focus on a row that still exists.
    pub(crate) fn core_state_changed(&mut self, ui: &AppWindow) {
        let changed = self.follow_core_state(ui);
        self.redraw_for_state(ui, changed);
    }

    /// The second half of `core_state_changed`, apart so that the loop can
    /// look for the host's picture between the two.
    pub(crate) fn redraw_for_state(&mut self, ui: &AppWindow, changed: bool) {
        if changed && ui.get_page() == Page::Settings {
            let t = std::time::Instant::now();
            self.settings_screen(ui);
            let f = ui.global::<Focus>();
            let last = (self.target_count(ui) - 1).max(0);
            if f.get_main_index() > last {
                f.set_main_index(last);
            }
            self.detail.settings_us += t.elapsed().as_micros() as u64;
        }
    }

    /// The top bar's clock (`--core`): the phone's local time, or nothing
    /// before the phone has set it. Returns whether the text changed.
    pub(crate) fn tick_clock(&mut self, ui: &AppWindow) -> bool {
        if let Some(offset) = clock::offset_of(&self.state) {
            self.clock.1 = Some(offset);
            self.drives.offset = Some(offset);
        }
        // The car's own time first: it is there without a phone.
        let of_car = self.vehicle.clock.map(|clock| clock.text(std::time::Instant::now()));
        let text = of_car.or_else(|| clock::text(clock::now_ms() / 1000, self.clock.1)).unwrap_or_default();
        if text == self.clock.0 {
            return false;
        }
        ui.set_clock(text.as_str().into());
        self.clock.0 = text;
        if self.setup.as_ref().is_some_and(|f| f.step() == setup::Step::Time) {
            self.show_setup(ui);
        }
        true
    }
}
