//! Community tilesets (spec 11): the `.mptiles` package, its three ids, validation, autotiling,
//! zones and the decor solver that skins a generated level (10 sec 10).

pub mod autotile;
pub mod image;
pub mod manifest;
pub mod selftest;
pub mod zip;

pub use manifest::{load, load_expecting, Anchor, Anim, Role, Tile, Tileset};
pub mod skin;
pub use skin::skin;
