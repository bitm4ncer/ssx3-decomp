//! Handoff between the game's HUD hooks and the renderer.
//!
//! The race progress map draws outside the HUD element system: its draw
//! hook records which DeferMan buckets it created (the buckets allocated
//! after the ones that existed before the call — the bucket pool is a
//! bump allocator, so a record created during the call has a higher
//! address than every record created earlier in the frame) and how far
//! they should slide (`SSX3_HUD_EDGE`); the renderer's draw preparation
//! reads this per frame and shifts those buckets' vertices.

use std::sync::Mutex;

/// The race progress map's DeferMan bucket pointers and the slide to
/// apply to their vertices, in frame buffer pixels. Written by the game
/// thread's draw hook, read by the renderer's draw preparation.
pub static PROGRESS_MAP: Mutex<(f32, Vec<u32>)> = Mutex::new((0.0, Vec::new()));
