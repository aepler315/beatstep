//! `mpe-physics`: integer platformer physics, jump tables and reachability (spec 09).
//!
//! The game, the generator's verifier and replays all run this exact simulation, so they agree on
//! every machine. Executable reference: `spec/reference/physics_ref.py`.

pub mod jump;
pub mod profile;
pub mod reach;
pub mod selftest;
pub mod sim;

pub use jump::{free_flight, full_hold_ticks, landing_tick, solve_beat_jump, BeatJump, FlightSample, JumpTable};
pub use profile::{apex_units, default_profile, normalize, PhysicsProfile, PhysicsSpec, PHYSICS_VERSION, R, U};
pub use sim::{step, Body, GridWorld, Input, SetWorld, Tiles};
