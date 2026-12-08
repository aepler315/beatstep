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

/// `skin <level.json> <file.mptiles> [out.json]`: the skin of a level (10 sec 10). The level
/// file may be a level or the `{level, report}` that `gen` writes.
pub fn cmd_skin(args: &[String]) -> Result<(), String> {
    let (Some(lp), Some(tp)) = (args.get(1), args.get(2)) else {
        return Err("skin needs a level file and a .mptiles file".into());
    };
    let lv: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(lp).map_err(|e| format!("{lp}: {e}"))?)
        .map_err(|e| format!("{lp}: {e}"))?;
    let level = if lv.get("level").is_some() { lv["level"].clone() } else { lv };
    let r = mpe_tileset::load(&std::fs::read(tp).map_err(|e| format!("{tp}: {e}"))?);
    let ts = r.value.ok_or_else(|| serde_json::to_string(&r.diags).unwrap())?;
    let t = std::time::Instant::now();
    let s = mpe_tileset::skin(&level, &ts);
    eprintln!("skinned in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
    let v = s.value.ok_or_else(|| serde_json::to_string(&s.diags).unwrap())?;
    let text = serde_json::to_string(&v).unwrap();
    match args.get(3) {
        Some(o) => std::fs::write(o, text).map_err(|e| format!("{o}: {e}")),
        None => {
            println!("{text}");
            Ok(())
        }
    }
}
