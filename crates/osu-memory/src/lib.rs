//! Reading the memory of a running osu! stable process.
//!
//! Everything above this crate only sees the [`MemSource`] trait: "read N
//! bytes at address X" and "list the memory regions". The real process
//! ([`ProcessMemory`]) and the test fake (`fake::FakeMemory`, behind the
//! `fake` feature) both implement it, so osu!-specific code can be tested
//! without the game running.

mod offsets;
mod process;
mod process_memory;
mod scan;
mod signatures;
mod song_select;
mod source;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use offsets::{global_offset, local_offset, OffsetAddresses};
pub use process::{find_osu, is_alive, osu_processes};
pub use process_memory::ProcessMemory;
pub use scan::{scan_patterns, scan_patterns_below, Pattern};
pub use song_select::{Picked, Screen, SongSelect};
pub use source::{
    read_f32, read_f64, read_i32, read_ptr, read_string, read_u32, MemSource, Region,
};
