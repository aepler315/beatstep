//! Generator inputs that are not artifacts of their own: `GenParams`, `TileRules` and the
//! difficulty table (10 sec 3.1).

use mpe_core::{Diag, Diagnostics};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pits {
    Auto,
    Never,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndPolicy {
    LoopLastPhrase,
    Silence,
    StopAtSongEnd,
}

/// `mpe.gen-params/1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenParams {
    pub difficulty: u8,
    pub salt: u32,
    pub collectibles: bool,
    pub rhythm_hazards: bool,
    pub end_policy: EndPolicy,
    pub forgiveness_ms: Option<i64>,
    pub lethal_pits: Pits,
}

impl Default for GenParams {
    fn default() -> Self {
        GenParams {
            difficulty: 3,
            salt: 0,
            collectibles: true,
            rhythm_hazards: false,
            end_policy: EndPolicy::LoopLastPhrase,
            forgiveness_ms: None,
            lethal_pits: Pits::Auto,
        }
    }
}

impl GenParams {
    pub fn with(difficulty: u8, salt: u32) -> Self {
        GenParams { difficulty, salt, ..Default::default() }
    }

    /// Read the artifact. Unknown or missing optional fields take their defaults; a
    /// difficulty outside 1..5 is clamped with `GEN_PARAM_UNUSUAL`.
    pub fn from_json(v: &Value, diags: &mut Diagnostics) -> GenParams {
        let mut p = GenParams::default();
        let d = v["difficulty"].as_i64().unwrap_or(3);
        if !(1..=5).contains(&d) {
            diags.push(Diag::warning(
                "GEN_PARAM_UNUSUAL",
                format!("difficulty {d} is outside 1 to 5; using the nearest"),
            ));
        }
        p.difficulty = d.clamp(1, 5) as u8;
        p.salt = v["salt"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32;
        p.collectibles = v["collectibles"].as_bool().unwrap_or(true);
        p.rhythm_hazards = v["rhythm_hazards"].as_bool().unwrap_or(false);
        p.end_policy = match v["end_policy"].as_str() {
            Some("silence") => EndPolicy::Silence,
            Some("stop_at_song_end") => EndPolicy::StopAtSongEnd,
            _ => EndPolicy::LoopLastPhrase,
        };
        p.forgiveness_ms = v["forgiveness_ms"].as_i64();
        p.lethal_pits = match v["lethal_pits"].as_str() {
            Some("never") => Pits::Never,
            Some("always") => Pits::Always,
            _ => Pits::Auto,
        };
        p
    }

    /// The artifact form with every field written out, so equal parameters always hash alike.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "schema": "mpe.gen-params/1",
            "difficulty": self.difficulty,
            "salt": self.salt,
            "collectibles": self.collectibles,
            "rhythm_hazards": self.rhythm_hazards,
            "end_policy": match self.end_policy {
                EndPolicy::LoopLastPhrase => "loop_last_phrase",
                EndPolicy::Silence => "silence",
                EndPolicy::StopAtSongEnd => "stop_at_song_end",
            },
            "lethal_pits": match self.lethal_pits { Pits::Auto => "auto", Pits::Never => "never", Pits::Always => "always" },
        });
        if let Some(f) = self.forgiveness_ms {
            v["forgiveness_ms"] = json!(f);
        }
        v
    }
}

/// `mpe.tile-rules/1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileRules {
    pub physics_id: String,
    pub allow_oneway: bool,
    pub allow_hazards: bool,
    pub platform_min_tiles: i64,
    pub max_rise_tiles: i64,
    pub max_drop_tiles: i64,
    pub band_tiles: i64,
}

impl TileRules {
    /// The default tileset's rules (11 sec 3).
    pub fn default_for(physics_id: &str) -> TileRules {
        TileRules {
            physics_id: physics_id.to_string(),
            allow_oneway: true,
            allow_hazards: true,
            platform_min_tiles: 2,
            max_rise_tiles: 64,
            max_drop_tiles: 8,
            band_tiles: 24,
        }
    }

    pub fn from_json(v: &Value) -> Result<TileRules, String> {
        let int = |k: &str| v[k].as_i64().ok_or_else(|| format!("tile rules: {k} missing"));
        Ok(TileRules {
            physics_id: v["physics_id"].as_str().unwrap_or("").to_string(),
            allow_oneway: v["allow_oneway"].as_bool().unwrap_or(false),
            allow_hazards: v["allow_hazards"].as_bool().unwrap_or(false),
            platform_min_tiles: int("platform_min_tiles")?.clamp(1, 64),
            max_rise_tiles: int("max_rise_tiles")?.clamp(1, 64),
            max_drop_tiles: int("max_drop_tiles")?.clamp(1, 64),
            band_tiles: int("band_tiles")?.clamp(4, 256),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "schema": "mpe.tile-rules/1",
            "physics_id": self.physics_id,
            "allow_oneway": self.allow_oneway,
            "allow_hazards": self.allow_hazards,
            "platform_min_tiles": self.platform_min_tiles,
            "max_rise_tiles": self.max_rise_tiles,
            "max_drop_tiles": self.max_drop_tiles,
            "band_tiles": self.band_tiles,
        })
    }

    pub fn id(&self) -> String {
        mpe_core::content_id(&self.to_json()).unwrap_or_default()
    }
}

/// Which grid points a difficulty row offers (10 sec 3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridKind {
    /// Beats; every other beat when the section is faster than 140 BPM.
    BeatsThinned,
    Beats,
    /// Beats, plus half beats when section intensity is at least 700.
    BeatsHalfWhenIntense,
    Half,
    /// Half beats, plus quarter beats on onsets with salience at least 900.
    HalfQuarterOnsets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PitRule {
    Never,
    WhenIntense,
    Always,
}

/// One column of the difficulty table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Difficulty {
    pub level: u8,
    pub window_ms: i64,
    /// Max actions per second, times 1000.
    pub rate_milli: i64,
    pub grid: GridKind,
    pub hold_tol: i64,
    pub pits: PitRule,
    /// Ground hazards (`hop_hazard`) allowed.
    pub hazards: bool,
    /// Max rise per jump in tiles; `None` means the physics maximum.
    pub max_rise: Option<i64>,
    pub air_jumps: bool,
    /// Verb weights in the order of `Verb::ALL`.
    pub weights: [u32; 6],
}

pub const DIFFICULTY: [Difficulty; 5] = [
    Difficulty {
        level: 1,
        // 120 and 100 ms at d1 and d2 instead of the spec's 220 and 180, so easy
        // levels get real gaps (owner's decision, SPEC-NOTES 34k).
        window_ms: 120,
        rate_milli: 1000,
        grid: GridKind::BeatsThinned,
        hold_tol: 24,
        pits: PitRule::Never,
        hazards: false,
        max_rise: Some(2),
        air_jumps: false,
        weights: [60, 25, 15, 0, 0, 0],
    },
    Difficulty {
        level: 2,
        window_ms: 100,
        rate_milli: 1500,
        grid: GridKind::Beats,
        hold_tol: 18,
        pits: PitRule::Never,
        hazards: true,
        max_rise: Some(3),
        air_jumps: false,
        weights: [45, 25, 15, 15, 0, 0],
    },
    Difficulty {
        level: 3,
        window_ms: 150,
        rate_milli: 2000,
        grid: GridKind::BeatsHalfWhenIntense,
        hold_tol: 12,
        pits: PitRule::WhenIntense,
        hazards: true,
        max_rise: None,
        air_jumps: false,
        weights: [35, 25, 15, 20, 5, 0],
    },
    Difficulty {
        level: 4,
        window_ms: 120,
        rate_milli: 2600,
        grid: GridKind::Half,
        hold_tol: 8,
        pits: PitRule::Always,
        hazards: true,
        max_rise: None,
        air_jumps: true,
        weights: [30, 20, 15, 20, 5, 10],
    },
    Difficulty {
        level: 5,
        window_ms: 90,
        rate_milli: 3200,
        grid: GridKind::HalfQuarterOnsets,
        hold_tol: 4,
        pits: PitRule::Always,
        hazards: true,
        max_rise: None,
        air_jumps: true,
        weights: [25, 20, 15, 20, 5, 15],
    },
];

pub fn difficulty(level: u8) -> Difficulty {
    DIFFICULTY[(level.clamp(1, 5) - 1) as usize]
}
