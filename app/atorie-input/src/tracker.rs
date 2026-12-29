//! Turns raw key and mouse events into the lines the app reads. Pure logic, so it is tested here
//! and fed real events only on Windows.

use crate::keymap;
use serde::Serialize;
use std::collections::HashSet;

/// One line on stdout. The shapes match `docs/SPEC.md`.
#[derive(Serialize, Debug, PartialEq, Clone)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Line {
    Block { id: u8, down: bool },
    Move { dx: i32, dy: i32 },
    Click { down: bool },
    Release,
    Stop,
    // sent once, only when the stop shortcut could not be registered
    Hotkey { ok: bool },
}

impl Line {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("line serialises")
    }
}

/// Keys held right now, by scan code, and how many held keys each block has.
#[derive(Default)]
pub struct Keys {
    held: HashSet<(u8, bool)>,
    per_block: [u8; 11],
}

impl Keys {
    /// Auto-repeat is dropped: a key that is already held sends nothing.
    pub fn key(&mut self, scan: u8, e0: bool, down: bool) -> Vec<Line> {
        let Some(block) = keymap::block_for(scan, e0) else {
            return Vec::new();
        };
        let id = block as usize;
        if down {
            if !self.held.insert((scan, e0)) {
                return Vec::new();
            }
            self.per_block[id] += 1;
            // every new key says so, even when its block is already held
            vec![Line::Block {
                id: block,
                down: true,
            }]
        } else {
            if !self.held.remove(&(scan, e0)) {
                return Vec::new();
            }
            self.per_block[id] -= 1;
            // the block lifts only when its last held key is released
            if self.per_block[id] == 0 {
                vec![Line::Block {
                    id: block,
                    down: false,
                }]
            } else {
                Vec::new()
            }
        }
    }

    /// Lets go of everything (session lock, device removal, tracking stopped).
    pub fn release_all(&mut self) -> Vec<Line> {
        self.held.clear();
        self.per_block = [0; 11];
        vec![Line::Release]
    }
}

/// Sums relative mouse movement and emits at most one `move` per ~17 ms (60 a second).
#[derive(Default)]
pub struct Motion {
    dx: i64,
    dy: i64,
    last_sent_ms: Option<u64>,
}

const MIN_GAP_MS: u64 = 17;

impl Motion {
    pub fn add(&mut self, dx: i32, dy: i32) {
        self.dx += dx as i64;
        self.dy += dy as i64;
    }

    pub fn flush(&mut self, now_ms: u64) -> Option<Line> {
        if self.dx == 0 && self.dy == 0 {
            return None;
        }
        if let Some(last) = self.last_sent_ms
            && now_ms.saturating_sub(last) < MIN_GAP_MS
        {
            return None;
        }
        let line = Line::Move {
            dx: self.dx.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
            dy: self.dy.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
        };
        self.dx = 0;
        self.dy = 0;
        self.last_sent_ms = Some(now_ms);
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_sends_down_then_up() {
        let mut k = Keys::default();
        assert_eq!(
            k.key(0x1E, false, true),
            vec![Line::Block { id: 4, down: true }]
        ); // KeyA
        assert_eq!(
            k.key(0x1E, false, false),
            vec![Line::Block { id: 4, down: false }]
        );
    }

    #[test]
    fn auto_repeat_sends_nothing() {
        let mut k = Keys::default();
        k.key(0x1E, false, true);
        for _ in 0..5 {
            assert!(k.key(0x1E, false, true).is_empty());
        }
        assert_eq!(
            k.key(0x1E, false, false),
            vec![Line::Block { id: 4, down: false }]
        );
    }

    #[test]
    fn two_keys_in_one_block_lift_only_after_the_last_one() {
        let mut k = Keys::default();
        // KeyA and ShiftLeft are both block 4
        assert_eq!(
            k.key(0x1E, false, true),
            vec![Line::Block { id: 4, down: true }]
        );
        // a second key announces itself even though the block is already held
        assert_eq!(
            k.key(0x2A, false, true),
            vec![Line::Block { id: 4, down: true }]
        );
        assert!(k.key(0x1E, false, false).is_empty());
        assert_eq!(
            k.key(0x2A, false, false),
            vec![Line::Block { id: 4, down: false }]
        );
    }

    #[test]
    fn releasing_a_key_that_was_never_pressed_is_silent() {
        let mut k = Keys::default();
        assert!(k.key(0x1E, false, false).is_empty());
    }

    #[test]
    fn unmapped_keys_are_ignored() {
        let mut k = Keys::default();
        assert!(k.key(0x52, true, true).is_empty()); // Insert
        assert!(k.key(0x2A, true, true).is_empty()); // fake E0 2A
    }

    #[test]
    fn release_all_clears_held_keys() {
        let mut k = Keys::default();
        k.key(0x1E, false, true);
        assert_eq!(k.release_all(), vec![Line::Release]);
        // the key is no longer held, so its release sends nothing and its next press starts fresh
        assert!(k.key(0x1E, false, false).is_empty());
        assert_eq!(
            k.key(0x1E, false, true),
            vec![Line::Block { id: 4, down: true }]
        );
    }

    #[test]
    fn motion_is_summed_and_rate_limited() {
        let mut m = Motion::default();
        m.add(3, -1);
        assert_eq!(m.flush(0), Some(Line::Move { dx: 3, dy: -1 }));
        m.add(5, 0);
        assert_eq!(m.flush(10), None, "too soon, keep the movement for later");
        assert_eq!(m.flush(20), Some(Line::Move { dx: 5, dy: 0 }));
        assert_eq!(m.flush(100), None, "nothing to send");
    }

    #[test]
    fn motion_sends_at_most_sixty_a_second() {
        let mut m = Motion::default();
        let mut sent = 0;
        for ms in 0..1000u64 {
            m.add(1, 0);
            if m.flush(ms).is_some() {
                sent += 1;
            }
        }
        assert!((55..=60).contains(&sent), "sent {sent}");
    }

    #[test]
    fn lines_have_the_spec_shapes() {
        assert_eq!(
            Line::Block { id: 4, down: true }.to_json(),
            r#"{"t":"block","id":4,"down":true}"#
        );
        assert_eq!(
            Line::Move { dx: 12, dy: -3 }.to_json(),
            r#"{"t":"move","dx":12,"dy":-3}"#
        );
        assert_eq!(
            Line::Click { down: false }.to_json(),
            r#"{"t":"click","down":false}"#
        );
        assert_eq!(Line::Release.to_json(), r#"{"t":"release"}"#);
        assert_eq!(Line::Stop.to_json(), r#"{"t":"stop"}"#);
        assert_eq!(
            Line::Hotkey { ok: false }.to_json(),
            r#"{"t":"hotkey","ok":false}"#
        );
    }
}
