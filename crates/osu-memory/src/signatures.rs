//! What both osu! readers search for in osu!'s code, shared so the pattern
//! and the limits are written once.

use std::io;

use crate::{scan_patterns_below, MemSource, Pattern};

/// Code that uses the current beatmap. Both readers start from its match:
/// the address of the beatmap pointer is written 12 bytes before it.
pub(crate) const CURRENT_BEATMAP_CODE: &str = "F8 01 74 04 83 65";

/// How many matches of a code to try: a pattern can match more than once.
pub(crate) const MAX_MATCHES: usize = 24;

/// osu! is a 32-bit program, so all of its code is below 4 GB.
const ADDRESS_LIMIT: u64 = 1 << 32;

/// Searches osu!'s code for `N` patterns in one pass. One result per search,
/// in order, as [`scan_patterns_below`] gives them.
pub(crate) fn scan_osu_code<const N: usize>(
    source: &impl MemSource,
    searches: [(&Pattern, usize); N],
) -> io::Result<[io::Result<Vec<u64>>; N]> {
    let results = scan_patterns_below(source, &searches, ADDRESS_LIMIT)?;
    Ok(results
        .try_into()
        .expect("the scan gives one result per search"))
}
