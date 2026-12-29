//! Input side of Atorie: key table, held-key logic and output lines. No Windows code here, so it
//! runs and is tested anywhere. The Raw Input listener is in `win.rs` (Windows only).

pub mod keymap;
pub mod tracker;
