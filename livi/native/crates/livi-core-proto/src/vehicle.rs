// SPDX-FileCopyrightText: 2026 Thomas Hack
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! OpenP2000: the car's make and model as the phones are told, from
//! `LIVI_CAR_MAKE` and `LIVI_CAR_MODEL`. Without them LIVI's own names stay.
//! The helper inherits both from core.

const MAX: usize = 32;

pub fn make() -> String {
    named(std::env::var("LIVI_CAR_MAKE").ok(), "LIVI")
}

pub fn model(default: &str) -> String {
    named(std::env::var("LIVI_CAR_MODEL").ok(), default)
}

fn named(value: Option<String>, default: &str) -> String {
    let v = value.unwrap_or_default();
    match v.trim() {
        "" => default.to_owned(),
        v if v.len() > MAX || v.chars().any(char::is_control) => default.to_owned(),
        v => v.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usable_name_wins_and_anything_else_leaves_the_default() {
        let named = |v: &str| named(Some(v.to_owned()), "LIVI");
        assert_eq!(named(" 911 Carrera 4S "), "911 Carrera 4S");
        assert_eq!(named("  "), "LIVI");
        assert_eq!(named("a\nb"), "LIVI");
        assert_eq!(named(&"x".repeat(MAX + 1)), "LIVI");
        assert_eq!(super::named(None, "Universal"), "Universal");
    }
}
