// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Which look the interface has: the car's, or for a BMW with `OPENP2000_LOOK=amber` OpenP2000's.

use crate::*;
use openp2000_cars::profile::{SHARED, Style};

pub(crate) const ENV: &str = "OPENP2000_LOOK";

fn chosen(own: Style, name: Option<&str>) -> Style {
    if own.cic && name == Some("amber") { SHARED.style } else { own }
}

pub(crate) fn current() -> Style {
    chosen(car_profile::current().style, std::env::var(ENV).ok().as_deref())
}

/// The CIC look: the original's even letters, and the few icons only it has.
pub(crate) fn set_cic(ui: &AppWindow) {
    let theme = ui.global::<Theme>();
    theme.set_cic(true);
    livi_ui_model::settings::faults::set_line(68);
    theme.set_weight_text(500);
    theme.set_weight_strong(500);
    theme.set_weight_bold(500);
    let art = ui.global::<Art>();
    art.set_cic_menu(slint::Image::load_from_svg_data(include_bytes!("../../../livi-ui/ui/assets/cic/menu.svg")).unwrap_or_default());
    art.set_cic_audio(icon("VolumeUpOutlined"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use livi_core_proto::car::Car;

    #[test]
    fn only_the_bmw_can_go_back_to_amber() {
        let (bmw, porsche) = (car_profile::of(Car::Cic).style, car_profile::of(Car::Pcm30).style);
        assert!(chosen(bmw, None).cic && chosen(bmw, Some("other")).cic);
        assert_eq!(chosen(bmw, Some("amber")), SHARED.style);
        assert_eq!(chosen(porsche, Some("amber")), porsche);
    }
}
