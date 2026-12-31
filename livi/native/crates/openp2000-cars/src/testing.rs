// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! For the tests, here and in the UI.

use std::time::Instant;

use serde_json::json;

use crate::decoder::Message;

/// A message as if the listener had written it, `age` seconds old.
pub fn message(bus: u8, id: u32, age: u64, hex: &str, now: Instant) -> Message {
    let hex = hex.replace(' ', "");
    let d: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
    Message::read(&json!({"signal": "can", "bus": bus, "id": id, "age": age, "d": d}), now).unwrap().unwrap()
}
