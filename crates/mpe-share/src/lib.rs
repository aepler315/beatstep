//! `mpe-share`: level shares (spec 13 sec 6). A `.mpshare` file is gzip-compressed canonical
//! JSON (`schemas/level-share.schema.json`) holding everything a level was built from plus a
//! fingerprint excerpt of the sharer's file, and never any audio. Import matches the
//! recipient's file against the excerpt, rebuilds the level from the shared artifacts and
//! returns the playback timeline map; every problem is a warning, and the level always plays.

pub mod gzip;

use mpe_core::{content_id, Diag, Diagnostics, Outcome};
use mpe_fingerprint::{match_one, MatchResult, Print, Query};
use mpe_gen::{GenInput, GenOutput, GenParams, TileRules, GEN_VERSION};
use mpe_physics::{normalize, PhysicsSpec};
use serde_json::{json, Value};

pub const SHARE_SCHEMA: &str = "mpe.share/1";
/// Largest sample a share may carry: integers above 2^53 - 1 have no exact JSON spelling.
pub const MAX_SHARE_SAMPLE: i64 = (1 << 53) - 1;

fn share_samples_in_range(beats: &Value) -> bool {
    let ok = |x: &Value| x.as_i64().is_some_and(|s| (0..=MAX_SHARE_SAMPLE).contains(&s));
    let all = |a: &Value, f: &dyn Fn(&Value) -> bool| a.as_array().is_none_or(|xs| xs.iter().all(f));
    all(&beats["beats"], &ok)
        && all(&beats["onsets"], &|p| ok(&p[0]))
        && all(&beats["free_regions"], &|p| ok(&p[0]) && ok(&p[1]))
}

/// Largest share accepted, compressed and inflated (bytes).
pub const MAX_SHARE: usize = 8 << 20;
pub const MAX_INFLATED: usize = 64 << 20;
/// Equal-speed matches within this many ppm map by offset (13 sec 6.2).
pub const OFFSET_PPM: i64 = 500;

/// The tileset part of a share (13 sec 6.1).
#[derive(Clone, Debug, Default)]
pub struct ShareTileset {
    pub tileset_id: Option<String>,
    pub package_sha256: Option<String>,
    /// An `https://` address the tileset can be fetched from.
    pub url: Option<String>,
}

/// What a level was built from (13 sec 6.3).
pub struct ExportInput<'a> {
    pub title: Option<&'a str>,
    pub song_hint: Option<Value>,
    /// The beat artifact before any override.
    pub beats: &'a Value,
    pub structure: &'a Value,
    pub override_: Option<&'a Value>,
    /// Fingerprint excerpt of the sharer's file (07 sec 4).
    pub excerpt: &'a Value,
    pub params: &'a GenParams,
    pub physics: &'a PhysicsSpec,
    pub rules: &'a TileRules,
    pub tileset: ShareTileset,
    /// The level the sharer played; its `level_key` becomes `expected_level_key`.
    pub level: &'a Value,
    /// Extra fields (replays, scores), kept as they are.
    pub extras: Option<Value>,
}

fn spec_json(p: &PhysicsSpec) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
    v["schema"] = json!("mpe.physics-spec/1");
    v
}

/// The share JSON (before compression).
pub fn share_json(inp: &ExportInput) -> Outcome<Value> {
    let mut diags = Diagnostics::new();
    let profile = normalize(inp.physics);
    let Some(prof) = profile.value else {
        diags.push(Diag::error("SHARE_PHYSICS", "The physics of this level cannot be normalized."));
        return Outcome::fail(diags);
    };
    let Some(key) = inp.level["level_key"].as_str() else {
        diags.push(Diag::error("SHARE_NO_LEVEL", "The level has no level key."));
        return Outcome::fail(diags);
    };
    let mut ts = json!({
        "physics_id": prof.id(), "rules_id": inp.rules.id(),
        "physics": spec_json(inp.physics), "rules": inp.rules.to_json(),
    });
    if let Some(t) = &inp.tileset.tileset_id {
        ts["tileset_id"] = json!(t);
    }
    if let Some(t) = &inp.tileset.package_sha256 {
        ts["package_sha256"] = json!(t);
    }
    if let Some(u) = &inp.tileset.url {
        if u.starts_with("https://") {
            ts["url"] = json!(u);
        } else {
            diags.push(Diag::warning("SHARE_URL", "The tileset address is not https://, so it is left out."));
        }
    }
    let mut v = json!({
        "schema": SHARE_SCHEMA,
        "beats": inp.beats, "structure": inp.structure,
        "override": inp.override_.cloned().unwrap_or(Value::Null),
        "fingerprint_excerpt": inp.excerpt,
        "params": inp.params.to_json(),
        "tileset": ts,
        "gen_version": GEN_VERSION,
        "expected_level_key": key,
    });
    if let Some(t) = inp.title {
        v["title"] = json!(t.chars().take(200).collect::<String>());
    }
    if let Some(h) = &inp.song_hint {
        v["song_hint"] = h.clone();
    }
    if let Some(Value::Object(m)) = &inp.extras {
        for (k, x) in m {
            if v.get(k).is_none() {
                v[k] = x.clone();
            }
        }
    }
    Outcome::ok(v, diags)
}

/// `export_share`: the `.mpshare` bytes (gzip of canonical JSON).
pub fn export(inp: &ExportInput) -> Outcome<Vec<u8>> {
    let r = share_json(inp);
    let diags = r.diags;
    let Some(v) = r.value else {
        return Outcome::fail(diags);
    };
    match mpe_core::jcs(&v) {
        Ok(s) => Outcome::ok(gzip::compress(&s), diags),
        Err(e) => {
            let mut diags = diags;
            diags.push(Diag::error("SHARE_INTERNAL", e.to_string()));
            Outcome::fail(diags)
        }
    }
}

/// A parsed share.
#[derive(Clone, Debug)]
pub struct Share {
    pub json: Value,
    pub print: Print,
    pub physics: PhysicsSpec,
    pub rules: TileRules,
    pub params: GenParams,
}

const KNOWN: [&str; 11] = [
    "schema",
    "title",
    "song_hint",
    "beats",
    "structure",
    "override",
    "fingerprint_excerpt",
    "params",
    "tileset",
    "gen_version",
    "expected_level_key",
];

/// Parse and check a share: a broken file is an error; field problems are warnings with
/// defaults, and unknown fields are info.
pub fn parse(bytes: &[u8]) -> Outcome<Share> {
    let mut diags = Diagnostics::new();
    if bytes.len() > MAX_SHARE {
        diags.push(Diag::error("SHARE_TOO_LARGE", "This share file is too large."));
        return Outcome::fail(diags);
    }
    let text = if bytes.starts_with(&[0x1f, 0x8b]) {
        match gzip::decompress(bytes, MAX_INFLATED) {
            Ok(t) => t,
            Err(e) => {
                diags.push(Diag::error("SHARE_UNREADABLE", format!("This share file cannot be read: {e}.")));
                return Outcome::fail(diags);
            }
        }
    } else {
        bytes.to_vec()
    };
    let v: Value = match serde_json::from_slice(&text) {
        Ok(v) => v,
        Err(e) => {
            diags.push(Diag::error("SHARE_UNREADABLE", format!("This share file is not valid JSON: {e}.")));
            return Outcome::fail(diags);
        }
    };
    let Some(obj) = v.as_object() else {
        diags.push(Diag::error("SHARE_UNREADABLE", "This share file is not a share."));
        return Outcome::fail(diags);
    };
    if v["schema"] != SHARE_SCHEMA {
        diags.push(Diag::warning("SHARE_FIELD", "The share's schema is not mpe.share/1; reading it anyway."));
    }
    for k in obj.keys() {
        if !KNOWN.contains(&k.as_str()) {
            diags.push(Diag::info("SHARE_UNKNOWN_FIELD", format!("Unknown field {k:?} is kept but not used.")));
        }
    }
    for k in ["beats", "structure", "fingerprint_excerpt"] {
        if !v[k].is_object() {
            diags.push(Diag::error("SHARE_MISSING", format!("The share has no {k}.")));
            return Outcome::fail(diags);
        }
    }
    let print = match Print::from_artifact(&v["fingerprint_excerpt"]) {
        Ok(p) => p,
        Err(e) => {
            diags.push(Diag::warning(
                "SHARE_FIELD",
                format!("The fingerprint excerpt cannot be read ({e}); matching is skipped."),
            ));
            Print::default()
        }
    };
    // a spec that reads but does not normalize (a bad decimal string, say) falls back too, so
    // the level is built, and played, with the default physics the warning names
    let physics = match serde_json::from_value::<PhysicsSpec>(v["tileset"]["physics"].clone()) {
        Ok(p) if normalize(&p).value.is_some() => p,
        Ok(_) => {
            diags.push(Diag::warning(
                "SHARE_FIELD",
                "The share's physics cannot be normalized; the default physics is used.",
            ));
            PhysicsSpec::default_spec()
        }
        Err(_) => {
            diags.push(Diag::warning("SHARE_FIELD", "The share has no usable physics; the default physics is used."));
            PhysicsSpec::default_spec()
        }
    };
    let pid = normalize(&physics).value.map(|p| p.id()).unwrap_or_default();
    let rules = match TileRules::from_json(&v["tileset"]["rules"]) {
        Ok(r) => r,
        Err(_) => {
            diags.push(Diag::warning("SHARE_FIELD", "The share has no usable tile rules; the defaults are used."));
            TileRules::default_for(&pid)
        }
    };
    let params = GenParams::from_json(&v["params"], &mut diags);
    Outcome::ok(Share { json: v, print, physics, rules, params }, diags)
}

/// How the recipient's audio maps onto the shared timeline: `s_bundle = a·s_recipient + c`,
/// or, for kind `anchors`, piecewise through `(s_bundle, s_recipient)` anchors (08 sec 5).
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineMap {
    /// `offset`, `linear`, `anchors` or `identity`.
    pub kind: &'static str,
    pub a: f64,
    pub c: f64,
    pub offset_samples: i64,
    pub anchors: Vec<(i64, i64)>,
}

impl TimelineMap {
    pub fn identity() -> Self {
        TimelineMap { kind: "identity", a: 1.0, c: 0.0, offset_samples: 0, anchors: Vec::new() }
    }
    pub fn to_json(&self) -> Value {
        let mut v = json!({"kind": self.kind, "a": self.a, "c": self.c, "offset_samples": self.offset_samples});
        if !self.anchors.is_empty() {
            v["anchors"] = json!(self.anchors.iter().map(|&(b, r)| json!([b, r])).collect::<Vec<_>>());
        }
        v
    }
    /// Recipient sample for a bundle sample.
    pub fn to_recipient(&self, s: i64) -> i64 {
        if self.kind == "anchors" {
            if let Some(r) = mpe_align::map(&self.anchors, s) {
                return r;
            }
        }
        mpe_core::dmath::round_half_even((s as f64 - self.c) / self.a) as i64
    }
}

/// The result of an import.
pub struct Imported {
    pub level: Option<GenOutput>,
    pub map: TimelineMap,
    pub matched: Option<MatchResult>,
    /// Choices for the player when nothing matched: `play_anyway`, `analyze_as_new`.
    pub options: Vec<&'static str>,
}

/// `import_share` (13 sec 6.2) for a recipient's canonical PCM.
pub fn import(bytes: &[u8], pcm: &[f32]) -> Outcome<Imported> {
    let p = parse(bytes);
    let mut diags = p.diags;
    let Some(sh) = p.value else {
        return Outcome::fail(diags);
    };
    match import_parsed(&sh, pcm, &mut diags) {
        Some(v) => Outcome::ok(v, diags),
        None => Outcome::fail(diags),
    }
}

fn import_parsed(sh: &Share, pcm: &[f32], diags: &mut Diagnostics) -> Option<Imported> {
    // match the recipient's file against the excerpt
    let mut map = TimelineMap::identity();
    let mut options = Vec::new();
    let mut matched = None;
    if sh.print.records.is_empty() {
        diags.push(Diag::warning("SHARE_NO_MATCH", "This file could not be checked against the share."));
        options = vec!["play_anyway", "analyze_as_new"];
    } else {
        let q = Query::new(pcm, None);
        let m = match_one(&q, &sh.print);
        diags.extend(m.diags.into_iter().filter(|d| d.code != "FP_NO_MATCH"));
        let m = m.value.unwrap_or_default();
        if m.matched && m.speed_ppm.abs() <= OFFSET_PPM {
            map = TimelineMap {
                kind: "offset",
                a: 1.0,
                c: m.offset_samples as f64,
                offset_samples: m.offset_samples,
                anchors: Vec::new(),
            };
        } else if m.matched {
            diags.push(Diag::warning(
                "SHARE_SPEED_MISMATCH",
                format!(
                    "This file plays {:+.2} % faster than the sharer's; the level follows it with a time map.",
                    m.speed_ppm as f64 / 1e4
                ),
            ));
            // recording alignment on the excerpt's windows (08 sec 3)
            let r = mpe_align::refine_on_excerpt(&sh.print, &q, m.a, m.c_samples);
            diags.extend(r.diags);
            let f = r.value.unwrap_or(mpe_align::ExcerptFit { a: m.a, c: m.c_samples, anchors: Vec::new() });
            let kind = if f.anchors.is_empty() { "linear" } else { "anchors" };
            map = TimelineMap { kind, a: f.a, c: f.c, offset_samples: m.offset_samples, anchors: f.anchors };
        } else {
            diags.push(Diag::warning(
                "SHARE_NO_MATCH",
                "This file does not seem to be the shared song. Play it anyway, or analyze it as a new song.",
            ));
            options = vec!["play_anyway", "analyze_as_new"];
        }
        matched = Some(m);
    }
    // rebuild the level from the shared artifacts
    let v = &sh.json;
    // Beat, onset and free-region samples must be exact JSON integers (below 2^53) before the
    // overrides do arithmetic on them; anything else cannot come from a real analysis
    // (SPEC-NOTES 83h).
    if !share_samples_in_range(&v["beats"]) {
        diags.push(Diag::warning("SHARE_FIELD", "The share's beat times are out of range, so no level is built."));
        return finish(sh, None, map, matched, options, diags);
    }
    let beats = match v["override"].is_object() {
        true => {
            let r = mpe_beat::overrides::apply(&v["beats"], &v["override"]);
            diags.extend(r.diags);
            r.value.unwrap_or_else(|| v["beats"].clone())
        }
        false => v["beats"].clone(),
    };
    let override_id = v["override"].is_object().then(|| {
        v["override"]["id"].as_str().map(String::from).unwrap_or_else(|| content_id(&v["override"]).unwrap_or_default())
    });
    let id_of = |x: &Value| x["id"].as_str().map(String::from).unwrap_or_else(|| content_id(x).unwrap_or_default());
    let (bid, sid) = (id_of(&v["beats"]), id_of(&v["structure"]));
    // `parse` already replaced physics that do not normalize with the default
    let prof = normalize(&sh.physics);
    let Some(prof) = prof.value else {
        diags.push(Diag::warning("SHARE_FIELD", "The share's physics cannot be normalized, so no level is built."));
        return finish(sh, None, map, matched, options, diags);
    };
    let pid = prof.id();
    if v["tileset"]["physics_id"].as_str().is_some_and(|s| s != pid) {
        diags.push(Diag::warning("SHARE_FIELD", "The share's physics id does not match its physics."));
    }
    let r = mpe_gen::generate(&GenInput {
        beats: &beats,
        beats_id: &bid,
        structure: &v["structure"],
        structure_id: &sid,
        override_id: override_id.as_deref(),
        physics: &prof,
        physics_id: &pid,
        rules: &sh.rules,
        params: &sh.params,
        check_softlocks: true,
        transfer: None,
    });
    diags.extend(r.diags);
    finish(sh, r.value, map, matched, options, diags)
}

fn finish(
    sh: &Share,
    level: Option<GenOutput>,
    map: TimelineMap,
    matched: Option<MatchResult>,
    options: Vec<&'static str>,
    diags: &mut Diagnostics,
) -> Option<Imported> {
    let v = &sh.json;
    let key = level.as_ref().and_then(|o| o.level["level_key"].as_str()).unwrap_or("");
    if v["expected_level_key"].as_str() != Some(key) {
        let older = v["gen_version"].as_str().is_some_and(|g| g != GEN_VERSION);
        let why = if older { " The share was made with another generator version." } else { "" };
        diags.push(Diag::warning(
            "SHARE_KEY_MISMATCH",
            format!("This level differs from the one the sharer played.{why} It still plays."),
        ));
    }
    Some(Imported { level, map, matched, options })
}
