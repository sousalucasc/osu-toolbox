//! The kinds of slider curves.

/// The letter that starts a slider's points: `B`, `L`, `P` or `C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveKind {
    Bezier,
    Linear,
    PerfectCircle,
    Catmull,
}
