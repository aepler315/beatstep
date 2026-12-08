//! `mpe-core`: the deterministic core every other crate builds on (spec 04, 03).
//!
//! Everything here is bit-identical across x86-64, aarch64 and wasm32:
//! integer arithmetic, a pinned pure-Rust `libm`, an in-house PCG32 and RFC 8785 canonical JSON.

pub mod decimal;
pub mod diag;
pub mod dmath;
pub mod grid;
pub mod ids;
pub mod jcs;
pub mod pcg;
pub mod quantize;
pub mod selftest;
pub mod time;

pub use decimal::{parse_decimal, round_div};
pub use diag::{Diag, Diagnostics, Level3, Outcome};
pub use ids::{content_id, derive_seed, sha256_hex, strip_id_prefix};
pub use jcs::{jcs, JcsError};
pub use pcg::Pcg32;

/// Version of this crate's observable behaviour. Bump the minor on any change that can alter an output bit.
pub const CORE_VERSION: &str = "mpe-core/1.0.0";

/// Canonical analysis sample rate (Hz).
pub const SR: i64 = 22_050;
/// Analysis hop in samples.
pub const HOP: i64 = 256;
/// Physics ticks per second.
pub const TICK_HZ: i64 = 240;
/// Units per tile.
pub const U: i64 = 65_536;
/// Largest integer allowed in canonical JSON (I-JSON safe range).
pub const MAX_SAFE_INT: i64 = (1 << 53) - 1;
