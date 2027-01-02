// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! The themes of the interface. A car's profile names its own, the driver may choose another
//! (Settings > Screen > Theme). Here is what the programs need to know of one; how it looks is in
//! livi-ui/ui/openp2000/themes, one file each. `livi-ui/ui/openp2000/themes/README.md` says how
//! to add one.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    /// OpenP2000's own: amber, with glow.
    #[default]
    Amber,
    /// Flat grey tiles, after Porsche's newer PCM.
    Flat,
    /// Rob's (rlcodi): a list beside an arc, after the menus of the BMW's own CIC. 1280x480.
    Arc,
    /// Arc in black and graphite, with a band of light for the row under the knob. 1280x480.
    ArcModern,
}

impl Look {
    pub const ALL: [Self; 4] = [Self::Amber, Self::Flat, Self::Arc, Self::ArcModern];

    /// In files and variables.
    pub fn key(self) -> &'static str {
        match self {
            Self::Amber => "amber",
            Self::Flat => "flat",
            Self::Arc => "arc",
            Self::ArcModern => "arc-modern",
        }
    }

    /// For the driver.
    pub fn name(self) -> &'static str {
        match self {
            Self::Amber => "Amber",
            Self::Flat => "Flat",
            Self::Arc => "Arc",
            Self::ArcModern => "Arc Modern",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|look| look.key() == key)
    }

    /// Whether it is drawn for a screen of this size. Where it is not, it is not offered.
    pub fn fits(self, width: u32, height: u32) -> bool {
        match self {
            Self::Amber | Self::Flat => true,
            Self::Arc | Self::ArcModern => (width, height) == (1280, 480),
        }
    }

    /// The background; `None`: the interface's own.
    pub fn background(self) -> Option<[u8; 3]> {
        match self {
            Self::Amber => None,
            Self::Flat => Some([0x0e, 0x0e, 0x12]),
            Self::Arc => Some([0x0c, 0x0a, 0x0b]),
            Self::ArcModern => Some([0, 0, 0]),
        }
    }

    /// The accent, unless `OPENP2000_ACCENT` names one; `None`: the interface's own.
    pub fn accent(self) -> Option<[u8; 3]> {
        match self {
            Self::Amber => None,
            Self::Flat => Some([0xf0, 0x38, 0x32]),
            Self::Arc => Some([0xe8, 0x5a, 0x38]),
            Self::ArcModern => Some([0xff, 0x5f, 0x1f]),
        }
    }

    /// Whether it has Arc's parts (`livi-ui/ui/openp2000/themes/arc`).
    pub fn has_arc(self) -> bool {
        matches!(self, Self::Arc | Self::ArcModern)
    }

    /// A page starts with the knob on its first row (a list of choices on the one that is set)
    /// and the way back leads to the row it was left on; else a page starts on Back. Small
    /// screens have that order with every theme.
    pub fn starts_on_rows(self) -> bool {
        self.has_arc()
    }

    /// How many letters fit in one row of a list, where that is fewer than usual.
    pub fn row_letters(self) -> Option<usize> {
        self.has_arc().then_some(68)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_has_a_key_and_a_name_of_its_own() {
        for (i, look) in Look::ALL.into_iter().enumerate() {
            assert_eq!(Look::from_key(look.key()), Some(look));
            assert!(Look::ALL[..i].iter().all(|other| other.key() != look.key() && other.name() != look.name()));
        }
        assert_eq!(Look::from_key("Amber"), None);
    }

    #[test]
    fn every_screen_has_ambers() {
        for (width, height) in [(1280, 480), (800, 480), (640, 240), (480, 240), (400, 240)] {
            assert!(Look::Amber.fits(width, height));
        }
    }
}
