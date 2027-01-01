// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: `Action::OpenOnPhone`.

use livi_core_proto::message::PhoneApp;

use super::*;

const ALL: [PhoneApp; 4] = [PhoneApp::Home, PhoneApp::Maps, PhoneApp::Phone, PhoneApp::Music];

#[tokio::test]
async fn a_button_opens_carplay_s_home_or_an_app_from_behind() {
    let asks = [
        home(),
        StackCmd::RequestUi("maps:".into()),
        StackCmd::RequestUi("mobilephone:".into()),
        StackCmd::RequestUi("music:".into()),
    ];
    for (app, ask) in ALL.into_iter().zip(asks) {
        let mut rig = Rig::new();
        rig.connect(1, true);
        rig.want(Front::Livi);
        rig.drain();
        rig.p.open_on_phone(app);
        assert_eq!(rig.front(), Front::Projection);
        assert_eq!(rig.drain(), [stack(1, StackCmd::Keyframe), stack(1, ask)], "{app:?}");
        // The UI's own word that it shows the phone comes later: no Home after the app.
        rig.want(Front::Projection);
        assert!(rig.drain().is_empty(), "{app:?}");
    }
}

#[tokio::test]
async fn a_button_opens_the_same_on_android_auto() {
    let asks = [Command::Home, Command::OpenNavigation, Command::OpenPhone, Command::OpenMedia];
    for (app, ask) in ALL.into_iter().zip(asks) {
        let mut rig = Rig::new();
        rig.aa_connect(5, true);
        rig.aa_drain();
        rig.p.open_on_phone(app);
        assert_eq!(rig.front(), Front::Projection);
        assert_eq!(rig.aa_drain(), [aa(5, SessionCmd::Keyframe), command(5, ask)], "{app:?}");
    }
}

#[tokio::test]
async fn a_button_opens_nothing_without_a_phone_or_while_a_call_rings() {
    let mut rig = Rig::new();
    ALL.into_iter().for_each(|app| rig.p.open_on_phone(app));
    assert!(rig.drain().is_empty());
    assert_eq!(rig.front(), Front::Livi);

    rig.connect(1, true);
    let call = |rig: &mut Rig, phase| rig.p.on_event(CpEvent::Call { id: 1, phase });
    call(&mut rig, CallPhase::Ringing);
    rig.drain();
    ALL.into_iter().for_each(|app| rig.p.open_on_phone(app));
    assert!(rig.drain().is_empty());

    // During the call it opens, and stays in front after it.
    call(&mut rig, CallPhase::Active);
    rig.drain();
    rig.p.open_on_phone(PhoneApp::Maps);
    assert!(rig.drain().contains(&stack(1, StackCmd::RequestUi("maps:".into()))));
    call(&mut rig, CallPhase::Ended);
    assert_eq!(rig.front(), Front::Projection);
}

#[tokio::test]
async fn a_button_changes_nothing_below_the_reverse_camera() {
    let mut rig = Rig::new();
    rig.connect(1, true);
    let mut cfg = rig.p.config_seen.clone();
    cfg.camera_id = "camera-1".into();
    cfg.camera.main = true;
    rig.p.camera_found(true);
    rig.p.on_state(cfg, json!({ GEAR: -1 }).as_object().cloned().unwrap());
    assert_eq!(rig.front(), Front::Camera);
    rig.drain();
    ALL.into_iter().for_each(|app| rig.p.open_on_phone(app));
    assert!(rig.drain().is_empty());
    assert_eq!(rig.front(), Front::Camera);
}
