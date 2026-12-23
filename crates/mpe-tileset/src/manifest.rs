//! Loading and validating a tileset package (11 sec 1–4, 7, 8). Warn, don't block: only a
//! package that would crash, hang or exhaust memory is rejected.

use crate::autotile::{self, Mode};
use crate::image::{self, Image, MAX_PIXELS};
use crate::zip;
use mpe_core::{sha256_hex, Diag, Diagnostics, Outcome};
use mpe_gen::TileRules;
use mpe_physics::{default_profile, normalize, JumpTable, PhysicsProfile, PhysicsSpec, U};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_MANIFEST: usize = 4 << 20;
pub const MAX_DEPTH: usize = 64;
pub const MAX_TILES: usize = 65_536;
/// Cap on one sound's decoded samples, all channels together (2^22 f32 = 16 MiB, about 47 s of
/// 44.1 kHz stereo). A tiny FLAC of one constant value can expand to gigabytes, which none of
/// the ZIP or PNG caps see, so decoding stops here and the event is silent (SPEC-NOTES 45c).
pub const SFX_MAX_DECODED_SAMPLES: u64 = 1 << 22;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Solid,
    Oneway,
    Hazard,
    Decor,
    Background,
    Collectible,
    Checkpoint,
    Goal,
    Player,
}

impl Role {
    pub const ALL: [Role; 9] = [
        Role::Solid,
        Role::Oneway,
        Role::Hazard,
        Role::Decor,
        Role::Background,
        Role::Collectible,
        Role::Checkpoint,
        Role::Goal,
        Role::Player,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Role::Solid => "solid",
            Role::Oneway => "oneway",
            Role::Hazard => "hazard",
            Role::Decor => "decor",
            Role::Background => "background",
            Role::Collectible => "collectible",
            Role::Checkpoint => "checkpoint",
            Role::Goal => "goal",
            Role::Player => "player",
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        Role::ALL.iter().copied().find(|r| r.name() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anim {
    None,
    Beat,
    HalfBeat,
    Bar,
    Fps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    OnGround,
    UnderCeiling,
    Background,
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub key: String,
    pub role: Role,
    /// Index into `atlases` as written; it may name no atlas (warned at load). Such an index
    /// becomes `u64::MAX` when `fill_missing_roles` appends atlases.
    pub atlas: u64,
    /// `[x, y, w, h]` in atlas pixels, clipped to the atlas.
    pub frames: Vec<[u32; 4]>,
    pub anim: Anim,
    pub fps: u32,
    pub autotile: Option<String>,
    pub zone: Option<String>,
    pub weight: u32,
    pub anchor: Anchor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoGroup {
    pub mode: Mode,
    /// Reduced mask → tile key.
    pub map: BTreeMap<u32, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    pub labels: Vec<String>,
    pub min_intensity: i64,
    pub background: Option<String>,
    pub tint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parallax {
    pub file: String,
    pub factor_permille: i64,
    pub beat_pulse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecorExample {
    pub width: usize,
    pub height: usize,
    /// Row-major from the bottom row; `""` is empty.
    pub cells: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Tileset {
    pub id: String,
    pub name: String,
    pub version: String,
    pub authors: Vec<String>,
    pub license: String,
    pub description: String,
    pub homepage: String,
    pub tile_px: u32,
    pub atlases: Vec<Option<Image>>,
    pub atlas_files: Vec<String>,
    pub tiles: Vec<Tile>,
    pub autotile: BTreeMap<String, AutoGroup>,
    pub zones: BTreeMap<String, Zone>,
    pub parallax: Vec<Parallax>,
    pub parallax_images: BTreeMap<String, Image>,
    pub decor_example: Option<DecorExample>,
    pub sfx: BTreeMap<String, Vec<u8>>,
    pub physics: PhysicsProfile,
    /// The spec `physics` was normalized from.
    pub physics_spec: PhysicsSpec,
    pub rules: TileRules,
    pub physics_id: String,
    pub rules_id: String,
    pub package_sha256: String,
    /// Files shown as plain text (`LICENSE`, `README.md`).
    pub texts: BTreeMap<String, String>,
}

/// A tile can be drawn: it has frames and its atlas loaded. A tile whose atlas is missing or
/// unreadable keeps its rects but has no image (SPEC-NOTES 45g).
fn drawable(atlases: &[Option<Image>], t: &Tile) -> bool {
    !t.frames.is_empty() && usize::try_from(t.atlas).ok().and_then(|i| atlases.get(i)).is_some_and(|a| a.is_some())
}

impl Tileset {
    pub fn tile(&self, key: &str) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.key == key)
    }

    /// `t` has frames and an atlas image to draw them from.
    pub fn drawable(&self, t: &Tile) -> bool {
        drawable(&self.atlases, t)
    }

    /// Prefix of the keys `fill_missing_roles` copies in.
    pub const FILL_PREFIX: &'static str = "default:";

    /// Collision roles with no usable tile for every zone take `base`'s tiles (11 sec 8: the
    /// default tileset's art fills missing roles). A level made with other tile rules, such as a
    /// shared one with hazards for a tileset that allows none, then still shows every solid,
    /// one-way and hazard cell. Copied tiles keep their frames and autotile group, with keys and
    /// group names prefixed by `FILL_PREFIX` (and `#2`, `#3`, ... where the package already uses
    /// the name), `base`'s atlases appended and no zone. Returns the
    /// roles filled. Collision and ids are unchanged (SPEC-NOTES).
    pub fn fill_missing_roles(&mut self, base: &Tileset) -> Vec<Role> {
        let usable = |ts: &Tileset, r: Role| ts.tiles.iter().any(|t| t.role == r && t.zone.is_none() && ts.drawable(t));
        let roles: Vec<Role> = [Role::Solid, Role::Oneway, Role::Hazard]
            .into_iter()
            .filter(|&r| !usable(self, r) && usable(base, r))
            .collect();
        if roles.is_empty() {
            return roles;
        }
        let pre = Self::FILL_PREFIX;
        let shift = self.atlases.len() as u64;
        // An index past the package's own atlases named no atlas: keep it naming none, so the
        // appended default atlases do not give it an image its rects were never clipped to.
        for t in self.tiles.iter_mut().filter(|t| t.atlas >= shift) {
            t.atlas = u64::MAX;
        }
        self.atlases.extend(base.atlases.iter().cloned());
        self.atlas_files.extend(base.atlas_files.iter().cloned());
        // Copied names never replace the package's own tiles or groups (11 sec 8 fills roles, it
        // does not overwrite art): a name already taken gets `#2`, `#3`, ... (SPEC-NOTES 45i).
        let mut taken_keys: BTreeSet<String> = self.tiles.iter().map(|t| t.key.clone()).collect();
        let mut taken_groups: BTreeSet<String> = self.autotile.keys().cloned().collect();
        let fresh = |taken: &mut BTreeSet<String>, name: &str| {
            let mut n = format!("{pre}{name}");
            let mut i = 2u64;
            while taken.contains(&n) {
                n = format!("{pre}{name}#{i}");
                i += 1;
            }
            taken.insert(n.clone());
            n
        };
        let copied: Vec<&Tile> = base.tiles.iter().filter(|t| roles.contains(&t.role) && base.drawable(t)).collect();
        let mut key_map: BTreeMap<String, String> = BTreeMap::new();
        for t in &copied {
            if !key_map.contains_key(&t.key) {
                let n = fresh(&mut taken_keys, &t.key);
                key_map.insert(t.key.clone(), n);
            }
        }
        let mut group_map: BTreeMap<String, String> = BTreeMap::new();
        for t in &copied {
            let Some(g) = &t.autotile else { continue };
            if group_map.contains_key(g) {
                continue;
            }
            let name = fresh(&mut taken_groups, g);
            if let Some(grp) = base.autotile.get(g) {
                let mut grp = grp.clone();
                for k in grp.map.values_mut() {
                    // A variant that is not copied still gets a name of its own, so it cannot
                    // resolve to one of the package's tiles.
                    let n = match key_map.get(k.as_str()) {
                        Some(n) => n.clone(),
                        None => {
                            let n = fresh(&mut taken_keys, k);
                            key_map.insert(k.clone(), n.clone());
                            n
                        }
                    };
                    *k = n;
                }
                self.autotile.insert(name.clone(), grp);
            }
            group_map.insert(g.clone(), name);
        }
        for t in copied {
            let mut c = t.clone();
            c.key = key_map[&t.key].clone();
            c.atlas = t.atlas.saturating_add(shift);
            c.zone = None;
            c.autotile = t.autotile.as_ref().map(|g| group_map[g].clone());
            self.tiles.push(c);
        }
        roles
    }

    /// Jump height, full-jump distance at run speed and air time (11 sec 4), in thousandths of a
    /// tile and milliseconds.
    pub fn feel(&self) -> Value {
        feel(&self.physics)
    }

    /// The load report the picker shows.
    pub fn summary(&self, diags: &Diagnostics) -> Value {
        let roles: BTreeMap<&str, usize> =
            Role::ALL.iter().map(|r| (r.name(), self.tiles.iter().filter(|t| t.role == *r).count())).collect();
        json!({
            "schema": "mpe.tileset-report/1",
            "id": self.id,
            "name": self.name,
            "version": self.version,
            "authors": self.authors,
            "license": self.license,
            "description": self.description,
            "homepage": self.homepage,
            "tile_px": self.tile_px,
            "tiles": self.tiles.len(),
            "roles": roles,
            "zones": self.zones.keys().collect::<Vec<_>>(),
            "physics_id": self.physics_id,
            "rules_id": self.rules_id,
            "package_sha256": self.package_sha256,
            "physics": self.physics.to_artifact(),
            "rules": self.rules.to_json(),
            "feel": self.feel(),
            "diagnostics": diags,
        })
    }
}

pub fn feel(p: &PhysicsProfile) -> Value {
    let mut t = JumpTable::new(p, 8);
    let full = t.full_hold;
    // The table stops sampling a flight after `MAX_FLIGHT_SAMPLES` ticks; a full jump still
    // rising then has no landing in it, and its sampled apex is short. Those are worked out from
    // the motion itself (SPEC-NOTES 45r).
    let (apex, air) = match t.landing(full, 0) {
        Some(air) => (i128::from(t.apex(full)), i128::from(air)),
        None => full_jump(p).unwrap_or((i128::from(t.apex(full)), 0)),
    };
    json!({
        "jump_height_milli_tiles": milli(apex, U),
        "jump_distance_milli_tiles": milli(air * i128::from(p.run_speed), U),
        "air_time_ms": milli(air, mpe_core::TICK_HZ),
    })
}

/// Apex (units) and landing tick (1-based, back at takeoff height) of a full-hold jump from flat
/// ground with nothing in the way, worked out from the motion `mpe_physics::step` gives it
/// rather than tick by tick: while held and rising, `vy` drops `gravity_up` a tick; from the
/// last held tick on it drops `gravity_down` a tick to `-max_fall`; `y` moves by the new `vy`
/// each tick. `None` for a profile that cannot jump.
pub fn full_jump(p: &PhysicsProfile) -> Option<(i128, i128)> {
    let v = i128::from(p.jump_velocity);
    let gu = i128::from(p.gravity_up).max(1);
    let gd = i128::from(p.gravity_down).max(1);
    let m = i128::from(p.max_fall).max(1);
    let n = i128::from(mpe_physics::full_hold_ticks(p));
    if v <= 0 || n == 0 {
        return None;
    }
    // Held ticks 0..n: vy = v - (t + 1)·gu, positive for all but the last, which lies in
    // (-gu, 0] and may be clamped at -max_fall.
    let k = n - 1;
    let apex = k * v - gu * k * (k + 1) / 2;
    let last = (v - n * gu).max(-m);
    let y = apex + last;
    if y <= 0 {
        return Some((apex, n));
    }
    // After the hold, falling: vy_j = max(last - j·gd, -m). It reaches -m after `a` ticks.
    let a = if last <= -m { 0 } else { (last + m + gd - 1) / gd };
    let fall = |j: i128| j * last - gd * j * (j + 1) / 2;
    let free = (a - 1).max(0);
    if y + fall(free) <= 0 {
        // Lands while still speeding up: the first j in 1..=free with y + fall(j) <= 0.
        let (mut lo, mut hi) = (1, free);
        while lo < hi {
            let mid = (lo + hi) / 2;
            if y + fall(mid) <= 0 {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        return Some((apex, n + lo));
    }
    let rest = y + fall(free);
    Some((apex, n + free + (rest + m - 1) / m))
}

/// `num × 1000 / den` in i128, saturated to i64: an accepted physics block can be airborne for
/// hundreds of millions of ticks at the capped run speed, past i64 before the division (SPEC-NOTES).
fn milli(num: i128, den: i64) -> i64 {
    (num * 1000 / i128::from(den)).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

/// Nesting depth of a JSON text, without parsing it.
pub fn json_depth(bytes: &[u8]) -> usize {
    let (mut depth, mut max, mut in_str, mut esc) = (0usize, 0usize, false, false);
    for &b in bytes {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'[' | b'{' => {
                depth += 1;
                max = max.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    max
}

/// The most diagnostics one package load keeps; past it one `TS_TOO_MANY_DIAGNOSTICS` says how
/// many more were dropped (11 sec 8, SPEC-NOTES 45l).
pub const MAX_DIAGNOSTICS: usize = 1000;
/// The most characters a diagnostic's path or message keeps; longer ones end in "…".
pub const MAX_DIAGNOSTIC_TEXT: usize = 200;

struct Ctx {
    diags: Diagnostics,
    dropped: usize,
}

/// `s` cut to `MAX_DIAGNOSTIC_TEXT` characters.
fn clip(s: String) -> String {
    match s.char_indices().nth(MAX_DIAGNOSTIC_TEXT) {
        None => s,
        Some((i, _)) => format!("{}…", &s[..i]),
    }
}

impl Ctx {
    /// Keeps `d`, its path and message clipped, while under `MAX_DIAGNOSTICS`. A manifest under
    /// `MAX_MANIFEST` can still name a long key in a great many warnings, each of which used to
    /// copy it whole.
    fn push(&mut self, d: Diag) {
        if self.diags.len() >= MAX_DIAGNOSTICS {
            self.dropped += 1;
            return;
        }
        self.diags.push(Diag { path: clip(d.path), message: clip(d.message), ..d });
    }
    fn warn(&mut self, code: &str, path: impl Into<String>, msg: impl Into<String>) {
        self.push(Diag::warning(code, msg).at(path));
    }
    fn info(&mut self, code: &str, path: impl Into<String>, msg: impl Into<String>) {
        self.push(Diag::info(code, msg).at(path));
    }
    /// The diagnostics kept, and a note of how many were dropped.
    fn finish(mut self) -> Diagnostics {
        if self.dropped > 0 {
            self.diags.push(Diag::warning(
                "TS_TOO_MANY_DIAGNOSTICS",
                format!("{} more diagnostics were dropped (limit {MAX_DIAGNOSTICS})", self.dropped),
            ));
        }
        self.diags
    }
    fn unknown(&mut self, obj: &Map<String, Value>, known: &[&str], path: &str) {
        for k in obj.keys() {
            if !known.contains(&k.as_str()) {
                self.info("TS_UNKNOWN_FIELD", format!("{path}{k}"), format!("unknown field {k:?} is ignored"));
            }
        }
    }
    fn string(&mut self, obj: &Map<String, Value>, key: &str, path: &str, max: usize) -> Option<String> {
        match obj.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) if s.chars().count() <= max => Some(s.clone()),
            Some(Value::String(_)) => {
                self.warn("TS_FIELD", format!("{path}{key}"), format!("{key} is longer than {max} characters"));
                None
            }
            Some(_) => {
                self.warn("TS_FIELD", format!("{path}{key}"), format!("{key} should be a string"));
                None
            }
        }
    }
    fn int(&mut self, obj: &Map<String, Value>, key: &str, path: &str, lo: i64, hi: i64) -> Option<i64> {
        match obj.get(key) {
            None | Some(Value::Null) => None,
            Some(v) => match v.as_i64() {
                Some(n) if (lo..=hi).contains(&n) => Some(n),
                _ => {
                    self.warn(
                        "TS_FIELD",
                        format!("{path}{key}"),
                        format!("{key} should be a whole number from {lo} to {hi}"),
                    );
                    None
                }
            },
        }
    }
    fn boolean(&mut self, obj: &Map<String, Value>, key: &str, path: &str) -> Option<bool> {
        match obj.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => {
                self.warn("TS_FIELD", format!("{path}{key}"), format!("{key} should be true or false"));
                None
            }
        }
    }
}

fn valid_key(k: &str) -> bool {
    !k.is_empty()
        && k.len() <= 64
        && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
}

fn rect(v: &Value) -> Option<[u32; 4]> {
    let a = v.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut r = [0u32; 4];
    for (i, x) in a.iter().enumerate() {
        r[i] = u32::try_from(x.as_u64()?).ok().filter(|&n| n <= 16_384)?;
    }
    Some(r)
}

/// Physics block → profile (11 sec 4). Fields are laid over the default spec; a block that
/// cannot be normalized falls back to the default physics with a warning (SPEC-NOTES 7).
/// Returns the profile and the spec it came from (a share carries the spec, 13 sec 6.1).
fn physics(c: &mut Ctx, v: Option<&Value>) -> (PhysicsProfile, PhysicsSpec) {
    let Some(v) = v else {
        c.info("TS_DEFAULT_PHYSICS", "physics", "no physics block; the default physics is used");
        return (default_profile(), PhysicsSpec::default_spec());
    };
    let Some(obj) = v.as_object() else {
        c.warn("TS_FIELD", "physics", "physics should be an object; the default physics is used");
        return (default_profile(), PhysicsSpec::default_spec());
    };
    let mut base = serde_json::to_value(PhysicsSpec::default_spec()).unwrap();
    let fields: Vec<String> = base.as_object().unwrap().keys().cloned().collect();
    for (k, val) in obj {
        let path = format!("physics.{k}");
        if k == "schema" {
            if val != "mpe.physics-spec/1" {
                c.warn("TS_FIELD", path, "physics schema should be \"mpe.physics-spec/1\"");
            }
            continue;
        }
        if !fields.contains(k) {
            c.info("TS_UNKNOWN_FIELD", path, format!("unknown field {k:?} is ignored"));
            continue;
        }
        let ok = if k == "air_jumps" { val.is_i64() } else { val.is_string() };
        if ok {
            base[k] = val.clone();
        } else {
            let want = if k == "air_jumps" { "a whole number" } else { "a decimal string such as \"8\"" };
            c.warn("TS_FIELD", path, format!("{k} should be {want}; the default is used"));
        }
    }
    for k in &fields {
        if !obj.contains_key(k) {
            c.warn("TS_FIELD", format!("physics.{k}"), format!("{k} is missing; the default is used"));
        }
    }
    let spec: PhysicsSpec = serde_json::from_value(base).unwrap();
    let out = normalize(&spec);
    let failed = out.has_error();
    for d in out.diags {
        let path = format!("physics.{}", d.path);
        let msg = d.message.clone();
        let code = d.code.clone();
        if failed && d.level == mpe_core::Level3::Error {
            c.warn(&code, path, msg);
        } else {
            c.push(Diag { path, ..d });
        }
    }
    match out.value {
        Some(p) if !failed => (p, spec),
        _ => {
            c.warn("TS_PHYSICS_FALLBACK", "physics", "the physics block cannot be used; the default physics is used");
            (default_profile(), PhysicsSpec::default_spec())
        }
    }
}

fn rules(c: &mut Ctx, v: Option<&Value>, physics_id: &str) -> TileRules {
    let mut r = TileRules::default_for(physics_id);
    let Some(v) = v else { return r };
    let Some(obj) = v.as_object() else {
        c.warn("TS_FIELD", "generation", "generation should be an object; defaults are used");
        return r;
    };
    let p = "generation.";
    c.unknown(
        obj,
        &["allow_oneway", "allow_hazards", "platform_min_tiles", "max_rise_tiles", "max_drop_tiles", "band_tiles"],
        p,
    );
    if let Some(b) = c.boolean(obj, "allow_oneway", p) {
        r.allow_oneway = b;
    }
    if let Some(b) = c.boolean(obj, "allow_hazards", p) {
        r.allow_hazards = b;
    }
    if let Some(n) = c.int(obj, "platform_min_tiles", p, 1, 64) {
        r.platform_min_tiles = n;
    }
    if let Some(n) = c.int(obj, "max_rise_tiles", p, 1, 64) {
        r.max_rise_tiles = n;
    }
    if let Some(n) = c.int(obj, "max_drop_tiles", p, 1, 64) {
        r.max_drop_tiles = n;
    }
    if let Some(n) = c.int(obj, "band_tiles", p, 4, 256) {
        r.band_tiles = n;
    }
    r
}

const SFX_EVENTS: [&str; 6] = ["jump", "land", "collect", "checkpoint", "death", "goal"];
const TOP_FIELDS: [&str; 19] = [
    "schema",
    "id",
    "name",
    "version",
    "authors",
    "license",
    "description",
    "homepage",
    "tile_px",
    "atlases",
    "tiles",
    "autotile",
    "zones",
    "parallax",
    "physics",
    "generation",
    "decor_example",
    "sfx",
    "$schema",
];

/// Loads a `.mptiles` package. `value` is `None` only when an `error` diagnostic says why.
pub fn load(bytes: &[u8]) -> Outcome<Tileset> {
    let package_sha256 = format!("sha256:{}", sha256_hex(bytes));
    let ar = match zip::read(bytes) {
        Ok(a) => a,
        Err(d) => return Outcome::fail(vec![d]),
    };
    let mut c = Ctx { diags: Vec::new(), dropped: 0 };
    for d in ar.warnings.iter().cloned() {
        c.push(d);
    }
    let Some(mbytes) = ar.entries.get("tileset.json") else {
        return Outcome::fail(vec![Diag::error("TS_NO_MANIFEST", "tileset.json is missing")]);
    };
    if mbytes.len() > MAX_MANIFEST {
        return Outcome::fail(vec![Diag::error(
            "TS_TOO_LARGE",
            format!("tileset.json is {} bytes (limit {MAX_MANIFEST})", mbytes.len()),
        )]);
    }
    if json_depth(mbytes) > MAX_DEPTH {
        return Outcome::fail(vec![Diag::error("TS_TOO_LARGE", format!("tileset.json nests deeper than {MAX_DEPTH}"))]);
    }
    let m: Value = match serde_json::from_slice(mbytes) {
        Ok(v) => v,
        Err(e) => {
            return Outcome::fail(vec![Diag::error("TS_BAD_MANIFEST", format!("tileset.json is not valid JSON: {e}"))])
        }
    };
    let Some(obj) = m.as_object() else {
        return Outcome::fail(vec![Diag::error("TS_BAD_MANIFEST", "tileset.json is not a JSON object")]);
    };
    if let Some(t) = obj.get("tiles").and_then(|t| t.as_array()) {
        if t.len() > MAX_TILES {
            return Outcome::fail(vec![Diag::error("TS_TOO_LARGE", format!("{} tiles (limit {MAX_TILES})", t.len()))]);
        }
    }
    c.unknown(obj, &TOP_FIELDS, "");
    if obj.get("schema").and_then(|s| s.as_str()) != Some("mpe.tileset/1") {
        c.warn("TS_FIELD", "schema", "schema should be \"mpe.tileset/1\"");
    }
    let id = c.string(obj, "id", "", 128).filter(|s| !s.is_empty()).unwrap_or_else(|| {
        c.warn("TS_FIELD", "id", "id is missing; \"unnamed\" is used");
        "unnamed".into()
    });
    let name = c.string(obj, "name", "", 200).unwrap_or_else(|| {
        c.warn("TS_FIELD", "name", "name is missing; the id is used");
        id.clone()
    });
    let version = c.string(obj, "version", "", 200).unwrap_or_default();
    let description = c.string(obj, "description", "", 4000).unwrap_or_default();
    let homepage = c.string(obj, "homepage", "", 2000).unwrap_or_default();
    let license = c.string(obj, "license", "", 200).unwrap_or_default();
    if license.trim().is_empty() {
        c.warn("TS_NO_LICENSE", "license", "no license is given, so it is unclear how the art may be shared");
    }
    let authors: Vec<String> = match obj.get("authors") {
        None => Vec::new(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        Some(_) => {
            c.warn("TS_FIELD", "authors", "authors should be a list of names");
            Vec::new()
        }
    };
    let tile_px = c.int(obj, "tile_px", "", 4, 256).unwrap_or_else(|| {
        if obj.get("tile_px").is_none() {
            c.warn("TS_FIELD", "tile_px", "tile_px is missing; 16 is used");
        }
        16
    }) as u32;

    // Atlases.
    let mut budget = MAX_PIXELS;
    let mut atlases = Vec::new();
    let mut atlas_files = Vec::new();
    let mut digests: BTreeMap<String, String> = BTreeMap::new();
    let alist = obj.get("atlases").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    if alist.is_empty() {
        c.warn("TS_FIELD", "atlases", "no atlases; the default tileset's art is used");
    }
    for (i, a) in alist.iter().enumerate() {
        let path = format!("atlases[{i}]");
        let Some(file) = a.get("file").and_then(|f| f.as_str()) else {
            c.warn("TS_FIELD", &path, "atlas without a file");
            atlases.push(None);
            atlas_files.push(String::new());
            continue;
        };
        atlas_files.push(file.to_string());
        let Some(data) = ar.entries.get(file) else {
            c.warn("TS_MISSING_FILE", &path, format!("{file} is not in the package"));
            atlases.push(None);
            continue;
        };
        if let Some(want) = a.get("sha256").and_then(|s| s.as_str()) {
            // Each file is hashed once, however many atlases name it (SPEC-NOTES 45q).
            let have = digests.entry(file.to_string()).or_insert_with(|| format!("sha256:{}", sha256_hex(data)));
            if mpe_core::strip_id_prefix(want) != mpe_core::strip_id_prefix(have) {
                c.warn("TS_CHECKSUM", format!("{path}.sha256"), format!("{file} does not match its sha256"));
            }
        }
        match image::decode(data, &mut budget) {
            Err(d) => return Outcome::fail(vec![d.at(path)]),
            Ok(Err(e)) => {
                c.warn("TS_BAD_IMAGE", &path, format!("{file}: {e}"));
                atlases.push(None);
            }
            Ok(Ok(img)) => atlases.push(Some(img)),
        }
    }

    // Tiles.
    let mut tiles: Vec<Tile> = Vec::new();
    // Keys of the tiles kept so far, so a duplicate is found without walking the list (65 536
    // tiles took about 2 * 10^9 comparisons that way).
    let mut kept: BTreeSet<String> = BTreeSet::new();
    let tlist = obj.get("tiles").and_then(|a| a.as_array()).cloned().unwrap_or_default();
    let tile_fields = ["key", "role", "atlas", "rect", "frames", "anim", "fps", "autotile", "zone", "weight", "anchor"];
    for (i, t) in tlist.iter().enumerate() {
        let path = format!("tiles[{i}]");
        let Some(to) = t.as_object() else {
            c.warn("TS_FIELD", &path, "tile should be an object; ignored");
            continue;
        };
        c.unknown(to, &tile_fields, &format!("{path}."));
        let Some(key) = to.get("key").and_then(|k| k.as_str()).filter(|k| valid_key(k)) else {
            c.warn("TS_FIELD", format!("{path}.key"), "tile key must be 1–64 of a-z 0-9 _ . -; tile ignored");
            continue;
        };
        if kept.contains(key) {
            c.warn(
                "TS_DUPLICATE_KEY",
                format!("{path}.key"),
                format!("tile {key:?} is defined twice; the first is used"),
            );
            continue;
        }
        let Some(role) = to.get("role").and_then(|r| r.as_str()).and_then(Role::parse) else {
            c.warn("TS_FIELD", format!("{path}.role"), format!("tile {key:?} has no valid role; ignored"));
            continue;
        };
        // Checked as the full integer: narrowing first would wrap 2^32 to atlas 0 on wasm32 only.
        let atlas = c.int(to, "atlas", &format!("{path}."), 0, i64::MAX).unwrap_or(0) as u64;
        let img = usize::try_from(atlas).ok().and_then(|i| atlases.get(i)).and_then(|a| a.as_ref());
        if atlas >= atlases.len() as u64 {
            c.warn(
                "TS_FIELD",
                format!("{path}.atlas"),
                format!("tile {key:?} names atlas {atlas}, which does not exist"),
            );
        }
        let mut raw: Vec<[u32; 4]> = Vec::new();
        if let Some(r) = to.get("rect") {
            match rect(r) {
                Some(r) => raw.push(r),
                None => c.warn("TS_FIELD", format!("{path}.rect"), "rect should be [x, y, w, h] in pixels"),
            }
        }
        if let Some(fs) = to.get("frames") {
            match fs.as_array() {
                Some(a) => {
                    for (j, f) in a.iter().enumerate() {
                        match rect(f) {
                            Some(r) => raw.push(r),
                            None => c.warn("TS_FIELD", format!("{path}.frames[{j}]"), "frame should be [x, y, w, h]"),
                        }
                    }
                }
                None => c.warn("TS_FIELD", format!("{path}.frames"), "frames should be a list of rects"),
            }
        }
        if raw.is_empty() && !to.contains_key("rect") && !to.contains_key("frames") {
            c.warn("TS_FIELD", &path, format!("tile {key:?} has neither rect nor frames; the default art is used"));
        }
        let mut frames = Vec::new();
        for r in raw {
            let Some(img) = img else {
                frames.push(r);
                continue;
            };
            let x1 = (r[0] + r[2]).min(img.width);
            let y1 = (r[1] + r[3]).min(img.height);
            if r[0] >= img.width || r[1] >= img.height || r[2] == 0 || r[3] == 0 {
                c.warn("TS_RECT", &path, format!("tile {key:?}: rect {r:?} is outside the atlas; dropped"));
                continue;
            }
            if x1 < r[0] + r[2] || y1 < r[1] + r[3] {
                c.warn("TS_RECT", &path, format!("tile {key:?}: rect {r:?} runs past the atlas edge; clipped"));
            }
            frames.push([r[0], r[1], x1 - r[0], y1 - r[1]]);
        }
        let anim = match to.get("anim").and_then(|a| a.as_str()) {
            None => Anim::None,
            Some("none") => Anim::None,
            Some("beat") => Anim::Beat,
            Some("half_beat") => Anim::HalfBeat,
            Some("bar") => Anim::Bar,
            Some("fps") => Anim::Fps,
            Some(o) => {
                c.warn("TS_FIELD", format!("{path}.anim"), format!("unknown anim {o:?}; none is used"));
                Anim::None
            }
        };
        let fps = c.int(to, "fps", &format!("{path}."), 1, 60).unwrap_or(8) as u32;
        let anchor = match to.get("anchor").and_then(|a| a.as_str()) {
            None => {
                if role == Role::Background {
                    Anchor::Background
                } else {
                    Anchor::Any
                }
            }
            Some("on_ground") => Anchor::OnGround,
            Some("under_ceiling") => Anchor::UnderCeiling,
            Some("background") => Anchor::Background,
            Some("any") => Anchor::Any,
            Some(o) => {
                c.warn("TS_FIELD", format!("{path}.anchor"), format!("unknown anchor {o:?}; any is used"));
                Anchor::Any
            }
        };
        kept.insert(key.to_string());
        tiles.push(Tile {
            key: key.to_string(),
            role,
            atlas,
            frames,
            anim,
            fps,
            autotile: c.string(to, "autotile", &format!("{path}."), 128),
            zone: c.string(to, "zone", &format!("{path}."), 128),
            weight: c.int(to, "weight", &format!("{path}."), 0, 1000).unwrap_or(100) as u32,
            anchor,
        });
    }
    let keys: BTreeSet<&str> = tiles.iter().map(|t| t.key.as_str()).collect();

    // Autotile groups.
    let mut groups = BTreeMap::new();
    if let Some(a) = obj.get("autotile") {
        match a.as_object() {
            None => c.warn("TS_FIELD", "autotile", "autotile should be an object of groups"),
            Some(ao) => {
                for (g, gv) in ao {
                    let path = format!("autotile.{g}");
                    let mode = match gv.get("mode").and_then(|m| m.as_str()) {
                        Some("bitmask4") => Mode::Bitmask4,
                        Some("blob47") => Mode::Blob47,
                        _ => {
                            c.warn(
                                "TS_FIELD",
                                format!("{path}.mode"),
                                "mode should be bitmask4 or blob47; group ignored",
                            );
                            continue;
                        }
                    };
                    let valid = autotile::masks(mode);
                    let mut map = BTreeMap::new();
                    for (mk, tk) in gv.get("map").and_then(|m| m.as_object()).into_iter().flatten() {
                        let Some(mask) = mk.parse::<u32>().ok().filter(|m| valid.contains(m)) else {
                            c.warn(
                                "TS_FIELD",
                                format!("{path}.map.{mk}"),
                                format!("{mk:?} is not a {} mask", mode.name()),
                            );
                            continue;
                        };
                        match tk.as_str() {
                            Some(t) if keys.contains(t) => {
                                map.insert(mask, t.to_string());
                            }
                            _ => c.warn("TS_FIELD", format!("{path}.map.{mk}"), "names a tile that does not exist"),
                        }
                    }
                    let missing = valid.iter().filter(|m| !map.contains_key(m)).count();
                    if missing > 0 {
                        c.warn(
                            "TS_AUTOTILE_GAP",
                            &path,
                            format!("{missing} of {} masks have no tile; mask 0 or the base tile is used", valid.len()),
                        );
                    }
                    groups.insert(g.clone(), AutoGroup { mode, map });
                }
            }
        }
    }
    for t in &tiles {
        if let Some(g) = &t.autotile {
            if !groups.contains_key(g) {
                c.info(
                    "TS_NO_AUTOTILE",
                    "autotile",
                    format!("tile {:?} names autotile group {g:?}, which does not exist; it is drawn as is", t.key),
                );
            }
        }
    }

    // Zones.
    let mut zones = BTreeMap::new();
    if let Some(z) = obj.get("zones") {
        match z.as_object() {
            None => c.warn("TS_FIELD", "zones", "zones should be an object"),
            Some(zo) => {
                for (zn, zv) in zo {
                    let path = format!("zones.{zn}.");
                    let Some(zobj) = zv.as_object() else {
                        c.warn("TS_FIELD", format!("zones.{zn}"), "zone should be an object; ignored");
                        continue;
                    };
                    c.unknown(zobj, &["labels", "min_intensity", "background", "tint"], &path);
                    let labels = zobj
                        .get("labels")
                        .and_then(|l| l.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let min_intensity = c.int(zobj, "min_intensity", &path, 0, 1000).unwrap_or(0);
                    let background = c.string(zobj, "background", &path, 64);
                    if let Some(b) = &background {
                        if !keys.contains(b.as_str()) {
                            c.warn(
                                "TS_FIELD",
                                format!("{path}background"),
                                format!("background tile {b:?} does not exist"),
                            );
                        }
                    }
                    let tint = c.string(zobj, "tint", &path, 7).filter(|t| {
                        t.len() == 7 && t.starts_with('#') && t[1..].bytes().all(|b| b.is_ascii_hexdigit())
                    });
                    zones.insert(zn.clone(), Zone { labels, min_intensity, background, tint });
                }
            }
        }
    }
    for t in &tiles {
        if let Some(z) = &t.zone {
            if !zones.contains_key(z) {
                c.info("TS_UNUSED_TILE", "tiles", format!("tile {:?} is for zone {z:?}, which does not exist", t.key));
            }
        }
    }

    // Parallax.
    let mut parallax = Vec::new();
    let mut parallax_images = BTreeMap::new();
    for (i, p) in obj.get("parallax").and_then(|a| a.as_array()).into_iter().flatten().enumerate() {
        let path = format!("parallax[{i}]");
        let (Some(file), Some(f)) =
            (p.get("file").and_then(|f| f.as_str()), p.get("factor_permille").and_then(|f| f.as_i64()))
        else {
            c.warn("TS_FIELD", &path, "parallax layer needs file and factor_permille; ignored");
            continue;
        };
        let Some(data) = ar.entries.get(file) else {
            c.warn("TS_MISSING_FILE", &path, format!("{file} is not in the package"));
            continue;
        };
        match image::decode(data, &mut budget) {
            Err(d) => return Outcome::fail(vec![d.at(path)]),
            Ok(Err(e)) => c.warn("TS_BAD_IMAGE", &path, format!("{file}: {e}")),
            Ok(Ok(img)) => {
                parallax_images.insert(file.to_string(), img);
                parallax.push(Parallax {
                    file: file.into(),
                    factor_permille: f.clamp(0, 2000),
                    beat_pulse: p.get("beat_pulse").and_then(|b| b.as_bool()).unwrap_or(false),
                });
            }
        }
    }

    // Decor example.
    let mut decor_example = None;
    if let Some(d) = obj.get("decor_example") {
        let w = d.get("width").and_then(|x| x.as_u64()).filter(|&x| (1..=256).contains(&x));
        let h = d.get("height").and_then(|x| x.as_u64()).filter(|&x| (1..=256).contains(&x));
        let cells: Option<Vec<String>> = d
            .get("cells")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect());
        match (w, h, cells) {
            (Some(w), Some(h), Some(cells)) if cells.len() == (w * h) as usize => {
                for k in &cells {
                    if !k.is_empty() && !keys.contains(k.as_str()) {
                        c.warn(
                            "TS_FIELD",
                            "decor_example",
                            format!("decor_example names tile {k:?}, which does not exist"),
                        );
                    }
                }
                let (w, h) = (w as usize, h as usize);
                let empty_pair = |dx: usize, dy: usize| {
                    (0..h - dy).any(|y| {
                        (0..w - dx).any(|x| cells[y * w + x].is_empty() && cells[(y + dy) * w + x + dx].is_empty())
                    })
                };
                for (dir, dx, dy) in [("side by side", 1, 0), ("one above the other", 0, 1)] {
                    if (dx == 1 && w < 2) || (dy == 1 && h < 2) || !empty_pair(dx, dy) {
                        c.warn(
                            "TS_DECOR_EXAMPLE",
                            "decor_example",
                            format!("the example never has two empty cells {dir}, so open space cannot be decorated"),
                        );
                    }
                }
                decor_example = Some(DecorExample { width: w, height: h, cells });
            }
            _ => c.warn(
                "TS_FIELD",
                "decor_example",
                "decor_example needs width, height and width × height cells; ignored",
            ),
        }
    }

    // Sounds: decoded with the song decoder; unreadable sounds are silent.
    let mut sfx = BTreeMap::new();
    for (ev, f) in obj.get("sfx").and_then(|s| s.as_object()).into_iter().flatten() {
        let path = format!("sfx.{ev}");
        if !SFX_EVENTS.contains(&ev.as_str()) {
            c.info("TS_UNKNOWN_FIELD", &path, format!("unknown sound event {ev:?} is ignored"));
            continue;
        }
        let Some(file) = f.as_str() else {
            c.warn("TS_FIELD", &path, "sound should name a file");
            continue;
        };
        let Some(data) = ar.entries.get(file) else {
            c.warn("TS_MISSING_FILE", &path, format!("{file} is not in the package; the event is silent"));
            continue;
        };
        // Only the decode is checked: the canonical (downmixed, resampled) copy a song gets is
        // never built, and decoding stops at the sound budget before the PCM grows past it.
        let ext = file.rsplit_once('.').map(|(_, e)| e);
        match mpe_ingest::decode::decode_capped(data, ext, SFX_MAX_DECODED_SAMPLES) {
            Ok(d) if d.too_long => {
                c.warn(
                    "TS_BAD_SOUND",
                    &path,
                    format!("{file} decodes to more than {SFX_MAX_DECODED_SAMPLES} samples; the event is silent"),
                );
                continue;
            }
            Ok(d) if (mpe_ingest::MIN_SOURCE_RATE..=mpe_ingest::MAX_SOURCE_RATE).contains(&d.pcm.rate) => {}
            _ => {
                c.warn("TS_BAD_SOUND", &path, format!("{file} cannot be decoded; the event is silent"));
                continue;
            }
        }
        sfx.insert(ev.clone(), data.clone());
    }

    let texts = ["LICENSE", "LICENSE.txt", "README.md"]
        .iter()
        .filter_map(|n| ar.entries.get(*n).map(|b| (n.to_string(), String::from_utf8_lossy(b).into_owned())))
        .collect();

    // Physics, rules and ids.
    let (physics, physics_spec) = physics(&mut c, obj.get("physics"));
    let physics_id = physics.id();
    let rules = rules(&mut c, obj.get("generation"), &physics_id);
    let rules_id = rules.id();

    // Missing roles: the default tileset's art fills them. Ground, hazards and the player
    // shape the look of every level, so those are warnings; the rest is info (SPEC-NOTES).
    for r in [Role::Solid, Role::Hazard, Role::Player, Role::Oneway, Role::Collectible, Role::Checkpoint, Role::Goal] {
        if r == Role::Oneway && !rules.allow_oneway || r == Role::Hazard && !rules.allow_hazards {
            continue;
        }
        if !tiles.iter().any(|t| t.role == r && drawable(&atlases, t)) {
            let msg = format!("no usable {} tile; the default tileset's art is used", r.name());
            if matches!(r, Role::Solid | Role::Hazard | Role::Player) {
                c.warn("TS_MISSING_ROLE", "tiles", msg);
            } else {
                c.info("TS_MISSING_ROLE", "tiles", msg);
            }
        }
    }
    let ts = Tileset {
        id,
        name,
        version,
        authors,
        license,
        description,
        homepage,
        tile_px,
        atlases,
        atlas_files,
        tiles,
        autotile: groups,
        zones,
        parallax,
        parallax_images,
        decor_example,
        sfx,
        physics,
        physics_spec,
        rules,
        physics_id,
        rules_id,
        package_sha256,
        texts,
    };
    Outcome::ok(ts, c.finish())
}

/// Loads a package fetched from a link that came with a hash (11 sec 10). A mismatch is a
/// warning and the package is not used.
pub fn load_expecting(bytes: &[u8], expected_sha256: &str) -> Outcome<Tileset> {
    let have = sha256_hex(bytes);
    if mpe_core::strip_id_prefix(expected_sha256) != have {
        return Outcome {
            value: None,
            diags: vec![Diag::warning(
                "TS_HASH_MISMATCH",
                "the downloaded tileset does not match the hash its index lists, so it was not used",
            )],
        };
    }
    load(bytes)
}
