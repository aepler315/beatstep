//! `pack-tileset`, `tileset` and `skin` commands (spec 11).

use std::path::Path;

/// Every file under `dir`, as `(name with / separators, bytes)`, sorted by name.
fn collect(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let mut ents: Vec<_> = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().collect();
    ents.sort_by_key(|e| e.file_name());
    for e in ents {
        let p = e.path();
        if p.is_dir() {
            collect(&p, base, out)?;
        } else {
            let rel =
                p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>();
            out.push((rel.join("/"), std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?));
        }
    }
    Ok(())
}

/// `pack-tileset <dir> <out.mptiles>`: a deterministic package of the folder (deflated).
pub fn cmd_pack(args: &[String]) -> Result<(), String> {
    let (Some(dir), Some(out)) = (args.get(1), args.get(2)) else {
        return Err("pack-tileset needs a folder and an output file".into());
    };
    let mut files = Vec::new();
    collect(Path::new(dir), Path::new(dir), &mut files)?;
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    let bytes = mpe_tileset::zip::write(&refs, true);
    let r = mpe_tileset::load(&bytes);
    for d in &r.diags {
        eprintln!("{:?} {} {}: {}", d.level, d.code, d.path, d.message);
    }
    let ts = r.value.ok_or("the package does not load")?;
    std::fs::write(out, &bytes).map_err(|e| format!("{out}: {e}"))?;
    eprintln!("{} files, {} bytes, {}", files.len(), bytes.len(), ts.package_sha256);
    Ok(())
}

/// `tileset <file.mptiles>`: the load report the picker shows.
pub fn cmd_tileset(args: &[String]) -> Result<(), String> {
    let p = args.get(1).ok_or("tileset needs a .mptiles file")?;
    let bytes = std::fs::read(p).map_err(|e| format!("{p}: {e}"))?;
    let r = mpe_tileset::load(&bytes);
    match r.value {
        Some(ts) => println!("{}", serde_json::to_string_pretty(&ts.summary(&r.diags)).unwrap()),
        None => println!("{}", serde_json::to_string_pretty(&serde_json::json!({"diagnostics": r.diags})).unwrap()),
    }
    Ok(())
}

/// The default tileset, whose art fills roles another tileset has no tile for (11 sec 8).
const DEFAULT_TILESET: &[u8] = include_bytes!("../../../assets/tilesets/default.mptiles");

/// `skin <level.json> <file.mptiles> [out.json]`: the skin of a level (10 sec 10). The level
/// file may be a level or the `{level, report}` that `gen` writes. Collision roles the package
/// has no art for are drawn with the default tileset's tiles.
pub fn cmd_skin(args: &[String]) -> Result<(), String> {
    skin_with(args, &mut |line| eprintln!("{line}"))
}

/// `cmd_skin`, with each of the package's and the skin's diagnostics passed to `warn` as
/// `CODE message`: the skin's own `diagnostics` hold only the skin's, so a package warning
/// (art drawn with the default tileset, a checksum, clamped physics) was lost (SPEC-NOTES 45k).
fn skin_with(args: &[String], warn: &mut dyn FnMut(String)) -> Result<(), String> {
    let (Some(lp), Some(tp)) = (args.get(1), args.get(2)) else {
        return Err("skin needs a level file and a .mptiles file".into());
    };
    let lv: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(lp).map_err(|e| format!("{lp}: {e}"))?)
        .map_err(|e| format!("{lp}: {e}"))?;
    let level = if lv.get("level").is_some() { lv["level"].clone() } else { lv };
    let bytes = std::fs::read(tp).map_err(|e| format!("{tp}: {e}"))?;
    let t = std::time::Instant::now();
    let s = mpe_tileset::skin::skin_package(&level, &bytes, DEFAULT_TILESET);
    eprintln!("skinned in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    let v = s.value.ok_or_else(|| serde_json::to_string(&s.diags).unwrap())?;
    for d in &s.diags {
        warn(format!("{} {}", d.code, d.message));
    }
    let text = serde_json::to_string(&v).unwrap();
    match args.get(3) {
        Some(o) => std::fs::write(o, text).map_err(|e| format!("{o}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use mpe_core::grid::{Grid, HAZARD, SOLID};
    use mpe_tileset::image::{encode, Image};
    use serde_json::{json, Value};

    #[test]
    fn skin_draws_missing_hazard_art_with_the_default_tileset() {
        // a package with ground and a player but no hazard tile, skinning a level with spikes:
        // the hazard cells used to stay palette 0, invisible but lethal (11 sec 8)
        let m = json!({"schema": "mpe.tileset/1", "id": "bare", "name": "Bare", "license": "CC0-1.0",
                       "tile_px": 16, "atlases": [{"file": "a.png"}],
                       "tiles": [{"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16]},
                                 {"key": "player", "role": "player", "atlas": 0, "rect": [16, 0, 16, 16]}]});
        let png = encode(&Image { width: 32, height: 16, rgba: vec![200; 32 * 16 * 4] });
        let mj = serde_json::to_vec(&m).unwrap();
        let pkg = mpe_tileset::zip::write(&[("tileset.json", &mj), ("a.png", &png)], true);
        let mut g = Grid::new(6, 3, 0);
        for x in 0..6 {
            g.set(x, 0, SOLID);
        }
        for x in [2, 3] {
            g.set(x, 1, HAZARD);
        }
        let lv = json!({"schema": "mpe.level/1", "level_key": "sha256:00", "zones": [],
                        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()}});
        let dir = std::env::temp_dir().join(format!("mpe-cli-skin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (lp, tp, op) = (dir.join("level.json"), dir.join("bare.mptiles"), dir.join("skin.json"));
        std::fs::write(&lp, serde_json::to_vec(&lv).unwrap()).unwrap();
        std::fs::write(&tp, &pkg).unwrap();
        let path = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let mut lines = Vec::new();
        super::skin_with(&["skin".into(), path(&lp), path(&tp), path(&op)], &mut |l| lines.push(l)).unwrap();
        // the package's own warnings reach the user too: the hazard art comes from the default
        assert!(lines.iter().any(|l| l.starts_with("TS_MISSING_ROLE") && l.contains("hazard")), "{lines:?}");
        let s: Value = serde_json::from_slice(&std::fs::read(&op).unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
        let cells: Vec<&str> = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap())
            .unwrap()
            .iter()
            .map(|&i| pal[i as usize].as_str())
            .collect();
        let base = mpe_tileset::load(super::DEFAULT_TILESET).value.unwrap();
        let spikes = mpe_tileset::skin::role_tile(&base, mpe_tileset::Role::Hazard, None).unwrap();
        // row 1 holds the spikes; the package's own ground stays its own
        for x in [2, 3] {
            assert_eq!(cells[6 + x], format!("default:{}", spikes.key), "{cells:?}");
        }
        assert!(cells[..6].iter().all(|&k| k == "ground"), "{cells:?}");
        assert_eq!(s["package_sha256"], json!(mpe_tileset::load(&pkg).value.unwrap().package_sha256));
    }

    #[test]
    fn zones_themed_by_function_guess_reach_generated_levels() {
        // A tileset zone that names a function guess ("chorus") but no section letter: the
        // generated level carries each section's guess, so skinning picks the zone for the
        // chorus sections (11 sec 6, SPEC-NOTES 45m).
        let fx = |n: &str| -> Value {
            let p = format!("{}/../../corpus/fixtures/{n}.json", env!("CARGO_MANIFEST_DIR"));
            serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
        };
        let (beats, structure) = (fx("beats_click_120"), fx("structure_ABABCB"));
        let p = mpe_physics::PhysicsProfile::from_artifact(&fx("physics_default")).unwrap();
        let pid = p.id();
        let rules = mpe_gen::TileRules::default_for(&pid);
        let params = mpe_gen::GenParams::with(2, 0);
        let inp = mpe_gen::GenInput {
            beats: &beats,
            beats_id: "sha256:00",
            structure: &structure,
            structure_id: "sha256:01",
            override_id: None,
            physics: &p,
            physics_id: &pid,
            rules: &rules,
            params: &params,
            check_softlocks: true,
            transfer: None,
        };
        let level = mpe_gen::generate(&inp).value.unwrap().level;
        let m = json!({"schema": "mpe.tileset/1", "id": "hooks", "name": "Hooks", "license": "CC0-1.0",
                       "tile_px": 16, "atlases": [{"file": "a.png"}],
                       "tiles": [{"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16]}],
                       "zones": {"hook": {"labels": ["chorus"], "tint": "gold"}}});
        let png = encode(&Image { width: 16, height: 16, rgba: vec![200; 16 * 16 * 4] });
        let mj = serde_json::to_vec(&m).unwrap();
        let ts =
            mpe_tileset::load(&mpe_tileset::zip::write(&[("tileset.json", &mj), ("a.png", &png)], true)).value.unwrap();
        let s = mpe_tileset::skin(&level, &ts).value.unwrap();
        let guesses: Vec<&str> =
            structure["sections"].as_array().unwrap().iter().map(|x| x["function_guess"].as_str().unwrap()).collect();
        let zones = s["zones"].as_array().unwrap();
        assert!(guesses.contains(&"chorus") && guesses.contains(&"verse"));
        assert_eq!(zones.len(), level["zones"].as_array().unwrap().len());
        for (z, lz) in zones.iter().zip(level["zones"].as_array().unwrap()) {
            let guess = guesses[lz["section"].as_u64().unwrap() as usize];
            assert_eq!(lz["function"], json!(guess), "the level zone carries its section's guess");
            let want = if guess == "chorus" { json!("hook") } else { Value::Null };
            assert_eq!(z["zone"], want, "section {} ({guess})", lz["section"]);
        }
    }
}
