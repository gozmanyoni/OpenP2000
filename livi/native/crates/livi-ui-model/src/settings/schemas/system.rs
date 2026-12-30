// SPDX-FileCopyrightText: 2025-2026 Lasse Heitgres
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

use crate::settings::node::{CustomPage, Kind, Label, Node};

fn page(
    route: &'static str,
    key: &'static str,
    text: &'static str,
    icon: &'static str,
    custom: CustomPage,
) -> Node {
    Node::route(
        route,
        Label::new(key, text),
        vec![Node::custom(Label::new(key, text), "carName", custom)],
    )
    .icon(icon)
}

pub fn schema() -> Node {
    let mut page = Node::route(
        "system",
        Label::new("settings.system", "System"),
        vec![
            page(
                "about",
                "settings.about",
                "About",
                "about",
                CustomPage::About,
            ),
            Node::route(
                "logs",
                Label::new("settings.logs", "Logs"),
                vec![
                    Node::checkbox(Label::new("settings.debugLogging", "Debug"), "debugLogging")
                        .icon("debugLogging"),
                ],
            )
            .icon("logs"),
            page(
                "softwareUpdate",
                "settings.softwareUpdate",
                "Software Update",
                "softwareUpdate",
                CustomPage::SoftwareUpdate,
            ),
            page(
                "restart",
                "settings.restartSystem",
                "Restart System",
                "restart",
                CustomPage::Restart,
            ),
            page(
                "poweroff",
                "settings.powerOff",
                "Power Off",
                "poweroff",
                CustomPage::PowerOff,
            ),
        ],
    )
    .icon("system");
    // The unit's web page switch: only where the server is in the image (web_setting::available).
    if let (Some(setting), Kind::Route { children, .. }) =
        (crate::settings::web_setting::node(), &mut page.kind)
    {
        children.push(setting);
    }
    // OpenP2000 (fork only): SSH access, only where /bin/p2000-ssh is installed
    // (the P2000). Not in this crate's tests: one of them points the helper
    // at a fake, which would change the tree the other tests compare.
    if !cfg!(test)
        && let (Some(ssh), crate::settings::node::Kind::Route { children, .. }) =
            (crate::settings::ssh_access::node(), &mut page.kind)
    {
        children.push(ssh);
    }
    // OpenP2000 (fork only): the first-start setup's page, where the setup exists
    // (the in-car Wi-Fi table of the P2000's NAND kernel).
    if let (Some(setup), Kind::Route { children, .. }) =
        (crate::settings::first_setup::node(), &mut page.kind)
    {
        children.push(setup);
    }
    // OpenP2000 (fork only): the touch panel's calibration, where there is one.
    if let (Some(touch), Kind::Route { children, .. }) =
        (crate::settings::touch_panel::node(), &mut page.kind)
    {
        children.push(touch);
    }
    page
}
