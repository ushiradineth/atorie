//! Raw Input scan code (plus the E0 flag) to block id. Names follow KeyboardEvent.code and must
//! match `docs/blocks.json`; a test enforces that. Keys not listed here (Insert, numpad digits,
//! the fake E0 2A shift, Pause) are ignored, as the spec says.

/// (KeyboardEvent.code, set-1 scan code, E0 prefix, block id)
pub const KEYS: &[(&str, u8, bool, u8)] = &[
    ("Escape", 0x01, false, 0),
    ("Backquote", 0x29, false, 0),
    ("Digit1", 0x02, false, 0),
    ("Digit2", 0x03, false, 0),
    ("Tab", 0x0F, false, 0),
    ("KeyQ", 0x10, false, 0),
    ("KeyW", 0x11, false, 0),
    ("Digit3", 0x04, false, 1),
    ("Digit4", 0x05, false, 1),
    ("Digit5", 0x06, false, 1),
    ("KeyE", 0x12, false, 1),
    ("KeyR", 0x13, false, 1),
    ("KeyT", 0x14, false, 1),
    ("Digit6", 0x07, false, 2),
    ("Digit7", 0x08, false, 2),
    ("Digit8", 0x09, false, 2),
    ("KeyY", 0x15, false, 2),
    ("KeyU", 0x16, false, 2),
    ("KeyI", 0x17, false, 2),
    ("Digit9", 0x0A, false, 3),
    ("Digit0", 0x0B, false, 3),
    ("Minus", 0x0C, false, 3),
    ("Equal", 0x0D, false, 3),
    ("Backspace", 0x0E, false, 3),
    ("KeyO", 0x18, false, 3),
    ("KeyP", 0x19, false, 3),
    ("BracketLeft", 0x1A, false, 3),
    ("BracketRight", 0x1B, false, 3),
    ("Backslash", 0x2B, false, 3),
    ("Delete", 0x53, true, 3),
    ("CapsLock", 0x3A, false, 4),
    ("KeyA", 0x1E, false, 4),
    ("KeyS", 0x1F, false, 4),
    ("ShiftLeft", 0x2A, false, 4),
    ("KeyZ", 0x2C, false, 4),
    ("KeyX", 0x2D, false, 4),
    ("KeyD", 0x20, false, 5),
    ("KeyF", 0x21, false, 5),
    ("KeyG", 0x22, false, 5),
    ("KeyC", 0x2E, false, 5),
    ("KeyV", 0x2F, false, 5),
    ("KeyB", 0x30, false, 5),
    ("KeyH", 0x23, false, 6),
    ("KeyJ", 0x24, false, 6),
    ("KeyK", 0x25, false, 6),
    ("KeyN", 0x31, false, 6),
    ("KeyM", 0x32, false, 6),
    ("Comma", 0x33, false, 6),
    ("KeyL", 0x26, false, 7),
    ("Semicolon", 0x27, false, 7),
    ("Quote", 0x28, false, 7),
    ("Enter", 0x1C, false, 7),
    ("NumpadEnter", 0x1C, true, 7),
    ("Period", 0x34, false, 7),
    ("Slash", 0x35, false, 7),
    ("ShiftRight", 0x36, false, 7),
    ("PageUp", 0x49, true, 7),
    ("PageDown", 0x51, true, 7),
    ("Home", 0x47, true, 7),
    ("End", 0x4F, true, 7),
    ("ControlLeft", 0x1D, false, 8),
    ("MetaLeft", 0x5B, true, 8),
    ("AltLeft", 0x38, false, 8),
    ("Space", 0x39, false, 9),
    ("AltRight", 0x38, true, 10),
    ("MetaRight", 0x5C, true, 10),
    ("ContextMenu", 0x5D, true, 10),
    ("ControlRight", 0x1D, true, 10),
    ("ArrowLeft", 0x4B, true, 10),
    ("ArrowRight", 0x4D, true, 10),
    ("ArrowUp", 0x48, true, 10),
    ("ArrowDown", 0x50, true, 10),
];

/// The block for a key press, or `None` if the key is not one Atorie shows.
pub fn block_for(scan: u8, e0: bool) -> Option<u8> {
    KEYS.iter()
        .find(|(_, s, e, _)| *s == scan && *e == e0)
        .map(|(_, _, _, b)| *b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    fn blocks_json() -> BTreeMap<String, u8> {
        serde_json::from_str(include_str!("../../../docs/blocks.json")).expect("blocks.json parses")
    }

    #[test]
    fn every_key_in_blocks_json_maps_to_its_block() {
        let expected = blocks_json();
        for (name, block) in &expected {
            let entry = KEYS
                .iter()
                .find(|(n, ..)| n == name)
                .unwrap_or_else(|| panic!("{name} missing from the table"));
            assert_eq!(entry.3, *block, "{name} is in the wrong block");
        }
    }

    #[test]
    fn the_table_has_no_extra_keys() {
        let expected = blocks_json();
        for (name, ..) in KEYS {
            assert!(expected.contains_key(*name), "{name} is not in blocks.json");
        }
        assert_eq!(KEYS.len(), expected.len());
    }

    #[test]
    fn scan_codes_and_names_are_unique() {
        let codes: HashSet<_> = KEYS.iter().map(|(_, s, e, _)| (*s, *e)).collect();
        let names: HashSet<_> = KEYS.iter().map(|(n, ..)| *n).collect();
        assert_eq!(codes.len(), KEYS.len());
        assert_eq!(names.len(), KEYS.len());
    }

    #[test]
    fn scan_code_lookup_follows_the_e0_flag() {
        assert_eq!(block_for(0x1C, false), Some(7)); // Enter
        assert_eq!(block_for(0x1C, true), Some(7)); // NumpadEnter
        assert_eq!(block_for(0x1D, false), Some(8)); // ControlLeft
        assert_eq!(block_for(0x1D, true), Some(10)); // ControlRight
        assert_eq!(block_for(0x38, false), Some(8)); // AltLeft
        assert_eq!(block_for(0x38, true), Some(10)); // AltRight
        assert_eq!(block_for(0x4B, false), None); // numpad 4 without E0 is not an arrow
        assert_eq!(block_for(0x47, false), None); // numpad 7
        assert_eq!(block_for(0x52, true), None); // Insert is not shown
    }

    #[test]
    fn fake_shift_and_pause_are_ignored() {
        assert_eq!(block_for(0x2A, true), None); // the fake E0 2A that precedes arrow keys
        assert_eq!(block_for(0x45, false), None); // Pause, which Raw Input reports with E1
    }
}
