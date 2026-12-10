//! The browser's `TilesetView` draws every collision cell: a tileset with no hazard art takes
//! the default tileset's (11 sec 8, SPEC-NOTES 45d, 57c).

use mpe_core::grid::{Grid, HAZARD, SOLID};
use mpe_tileset::zip;
use mpe_wasm::TilesetView;
use serde_json::{json, Value};

fn default_pkg() -> Vec<u8> {
    std::fs::read(format!("{}/../../assets/tilesets/default.mptiles", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// The default package with its hazard tiles removed and hazards not allowed.
fn no_hazard_pkg() -> Vec<u8> {
    let a = zip::read(&default_pkg()).unwrap();
    let mut m: Value = serde_json::from_slice(&a.entries["tileset.json"]).unwrap();
    m["tiles"].as_array_mut().unwrap().retain(|t| t["role"] != "hazard");
    m["generation"] = json!({"allow_hazards": false});
    let mj = serde_json::to_vec(&m).unwrap();
    let e: Vec<(&str, &[u8])> = a
        .order
        .iter()
        .map(|n| (n.as_str(), if n == "tileset.json" { mj.as_slice() } else { a.entries[n].as_slice() }))
        .collect();
    zip::write(&e, true)
}

fn view(bytes: &[u8]) -> TilesetView {
    match TilesetView::new(bytes) {
        Ok(v) => v,
        Err(_) => panic!("the tileset does not load"),
    }
}

/// The palette keys of the hazard cells of a skinned level.
fn hazard_keys(v: &TilesetView, level: &Value, hazards: &[usize]) -> Vec<String> {
    let s: Value = match v.skin(&level.to_string()) {
        Ok(s) => serde_json::from_str(&s).unwrap(),
        Err(_) => panic!("skin failed"),
    };
    let pal: Vec<String> = serde_json::from_value(s["skin"]["palette"].clone()).unwrap();
    let col = mpe_tileset::skin::unrle(s["skin"]["collision"].as_str().unwrap()).unwrap();
    hazards.iter().map(|&i| pal[col[i] as usize].clone()).collect()
}

#[test]
fn hazard_cells_of_a_tileset_without_hazard_art_are_drawn_after_the_fill() {
    // a shared level with hazards, shown with a tileset that allows none
    let mut g = Grid::new(8, 3, 0);
    for c in 0..8 {
        g.set(c, 0, SOLID);
    }
    for c in [2, 3, 5] {
        g.set(c, 1, HAZARD);
    }
    let level = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let hazards = [8 + 2, 8 + 3, 8 + 5];

    let mut v = view(&no_hazard_pkg());
    // without the fill the hazard cells are palette entry 0, which the renderer skips
    assert!(hazard_keys(&v, &level, &hazards).iter().all(|k| k.is_empty()));

    let filled: Vec<String> = serde_json::from_str(&v.fill_missing_roles(&default_pkg())).unwrap();
    assert_eq!(filled, vec!["hazard"]);
    let info: Value = serde_json::from_str(&v.info()).unwrap();
    for k in hazard_keys(&v, &level, &hazards) {
        assert!(k.starts_with("default:"), "hazard cell skinned to {k:?}");
        let t = &info["tiles"][&k];
        assert_eq!(t["role"], "hazard");
        let atlas = t["atlas"].as_u64().unwrap() as usize;
        assert!(!v.atlas_rgba(atlas).is_empty(), "the renderer gets the default atlas");
    }

    // the default tileset itself has every role: nothing to fill
    let mut d = view(&default_pkg());
    assert_eq!(d.fill_missing_roles(&default_pkg()), "[]");
}
