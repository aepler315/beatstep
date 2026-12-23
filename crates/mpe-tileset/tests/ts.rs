//! TS-01..10 (spec 15) for the tileset crate.

use mpe_core::grid::{Grid, HAZARD, ONE_WAY, SOLID};
use mpe_core::Level3;
use mpe_tileset::autotile::{mask, masks, Mode};
use mpe_tileset::image::{encode, Image};
use mpe_tileset::{load, load_expecting, skin, zip};
use serde_json::{json, Value};

fn atlas(w: u32, h: u32) -> Vec<u8> {
    let rgba = (0..w * h).flat_map(|i| [(i % 251) as u8, (i / 7 % 253) as u8, 90, 255]).collect();
    encode(&Image { width: w, height: h, rgba })
}

fn minimal() -> Value {
    serde_json::from_str(
        r#"{
  "schema": "mpe.tileset/1",
  "id": "grassland",
  "name": "Grassland",
  "license": "CC0-1.0",
  "tile_px": 16,
  "atlases": [{"file": "atlas.png"}],
  "tiles": [
    {"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16], "autotile": "ground"},
    {"key": "spikes", "role": "hazard", "atlas": 0, "rect": [16, 0, 16, 16]},
    {"key": "player", "role": "player", "atlas": 0, "frames": [[0,16,16,24],[16,16,16,24]], "anim": "beat"}
  ],
  "physics": {"schema": "mpe.physics-spec/1", "run_speed_tps": "8", "ground_accel_tps2": "120",
              "ground_decel_tps2": "160", "air_accel_tps2": "60", "gravity_up_tps2": "48",
              "gravity_down_tps2": "72", "gravity_release_mult": "3", "jump_height_tiles": "3.5",
              "max_fall_tps": "20", "coyote_ms": "80", "jump_buffer_ms": "100",
              "hitbox_w_tiles": "0.75", "hitbox_h_tiles": "1.5", "air_jumps": 0}
}"#,
    )
    .unwrap()
}

fn package(m: &Value, extra: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mj = serde_json::to_vec(m).unwrap();
    let png = atlas(64, 64);
    let mut e: Vec<(&str, &[u8])> = vec![("tileset.json", &mj), ("atlas.png", &png)];
    for (n, b) in extra {
        e.push((n, b));
    }
    zip::write(&e, true)
}

fn codes(d: &[mpe_core::Diag], level: Level3) -> Vec<String> {
    d.iter().filter(|x| x.level == level).map(|x| x.code.clone()).collect()
}

fn default_pkg() -> Vec<u8> {
    std::fs::read(format!("{}/../../assets/tilesets/default.mptiles", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn ts01_minimal_example_loads_clean() {
    let r = load(&package(&minimal(), &[]));
    let ts = r.value.expect("loads");
    // The spec's example has no oneway, goal, checkpoint or collectible tile; the default art
    // fills those roles, which is info only.
    let warn: Vec<String> = r.diags.iter().filter(|d| d.level != Level3::Info).map(|d| d.message.clone()).collect();
    assert!(warn.is_empty(), "{warn:?}");
    assert_eq!(ts.tiles.len(), 3);
    assert_eq!(ts.physics_id, mpe_physics::default_profile().id());
    // A complete tileset has no diagnostics but the info about its physics.
    let d = load(&default_pkg());
    assert!(d.value.is_some());
    assert!(d.diags.iter().all(|x| x.level == Level3::Info), "{:?}", d.diags);
}

#[test]
fn ts02_ids() {
    let a = minimal();
    let mut b = minimal();
    b["physics"]["run_speed_tps"] = json!("8.0");
    let ta = load(&package(&a, &[])).value.unwrap();
    let tb = load(&package(&b, &[])).value.unwrap();
    assert_eq!(ta.physics_id, tb.physics_id);
    assert_eq!(ta.rules_id, tb.rules_id);
    assert_ne!(ta.package_sha256, tb.package_sha256);
    let mut c = minimal();
    c["generation"] = json!({"max_drop_tiles": 6});
    let tc = load(&package(&c, &[])).value.unwrap();
    assert_eq!(ta.physics_id, tc.physics_id);
    assert_ne!(ta.rules_id, tc.rules_id);
    let mut d = minimal();
    d["physics"]["run_speed_tps"] = json!("9");
    let td = load(&package(&d, &[])).value.unwrap();
    assert_ne!(ta.physics_id, td.physics_id);
    assert_ne!(ta.rules_id, td.rules_id);
    // Art does not change either id.
    let mut e = minimal();
    e["name"] = json!("Other art");
    e["tiles"][0]["rect"] = json!([16, 16, 16, 16]);
    let te = load(&package(&e, &[])).value.unwrap();
    assert_eq!((ta.physics_id.clone(), ta.rules_id.clone()), (te.physics_id, te.rules_id));
}

#[track_caller]
fn err_code(bytes: &[u8]) -> String {
    let r = load(bytes);
    assert!(r.value.is_none(), "should be rejected: {:?}", r.diags);
    let e = codes(&r.diags, Level3::Error);
    assert_eq!(e.len(), 1, "{:?}", r.diags);
    e[0].clone()
}

#[test]
fn ts03_resource_caps() {
    // Package size: just over 64 MB is rejected before anything is read.
    let big = vec![b'P'; zip::MAX_PACKAGE + 1];
    assert_eq!(err_code(&big), "TS_TOO_LARGE");
    // Entries: 4096 load, 4097 do not.
    let mj = serde_json::to_vec(&minimal()).unwrap();
    let png = atlas(64, 64);
    for (n, ok) in [(4096usize, true), (4097, false)] {
        let names: Vec<String> = (0..n - 2).map(|i| format!("x/{i}.txt")).collect();
        let mut e: Vec<(&str, &[u8])> = vec![("tileset.json", &mj), ("atlas.png", &png)];
        e.extend(names.iter().map(|s| (s.as_str(), &b""[..])));
        let r = load(&zip::write(&e, false));
        assert_eq!(r.value.is_some(), ok, "{n} entries");
    }
    // Single entry decompressed: 64 MB loads, one byte more does not. The data compresses about
    // 4:1, under the ratio cap, so the package stays under 64 MB.
    let mut rng = mpe_core::Pcg32::new(1, 2);
    let lowent: Vec<u8> = (0..zip::MAX_ENTRY as usize + 1).map(|_| rng.below(4) as u8).collect();
    let fast = |extra: &[(&str, &[u8])]| {
        let mj = serde_json::to_vec(&minimal()).unwrap();
        let png = atlas(64, 64);
        let mut e: Vec<(&str, &[u8])> = vec![("tileset.json", &mj), ("atlas.png", &png)];
        e.extend_from_slice(extra);
        zip::write_level(&e, 1)
    };
    for (n, ok) in [(zip::MAX_ENTRY as usize, true), (zip::MAX_ENTRY as usize + 1, false)] {
        let r = load(&fast(&[("blob.bin", &lowent[..n])]));
        assert_eq!(r.value.is_some(), ok, "{n} bytes");
        if !ok {
            assert_eq!(codes(&r.diags, Level3::Error), vec!["TS_TOO_LARGE"]);
        }
    }
    // Total decompressed: checked from the central directory before anything is inflated, so a
    // package listing more than 256 MB is rejected even if its data is cut short.
    let quarter = &lowent[..zip::MAX_ENTRY as usize];
    let pkg = fast(&[("a", quarter), ("b", quarter)]);
    assert!(load(&pkg).value.is_some());
    let mut raw = fast(&[("a", quarter), ("b", quarter), ("c", &lowent[..16]), ("d", &lowent[..16])]);
    // Declare c and d as 64 MB each in the central directory: 4 × 64 MB + manifest + atlas.
    let cd = raw.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]).unwrap();
    let cd_off = u32::from_le_bytes(raw[cd + 16..cd + 20].try_into().unwrap()) as usize;
    let mut p = cd_off;
    while p < cd {
        let nlen = u16::from_le_bytes(raw[p + 28..p + 30].try_into().unwrap()) as usize;
        let name = std::str::from_utf8(&raw[p + 46..p + 46 + nlen]).unwrap().to_string();
        if name == "c" || name == "d" {
            raw[p + 24..p + 28].copy_from_slice(&(zip::MAX_ENTRY as u32).to_le_bytes());
            raw[p + 20..p + 24].copy_from_slice(&(zip::MAX_ENTRY as u32 / 8).to_le_bytes());
        }
        p += 46 + nlen;
    }
    let r = load(&raw);
    assert_eq!(codes(&r.diags, Level3::Error), vec!["TS_TOO_LARGE"], "{:?}", r.diags);
    // PNG side: 16384 loads, 16385 does not (header only; the pixels would exceed the budget).
    for (w, ok) in [(16_384u32, true), (16_385, false)] {
        let img = encode(&Image { width: w, height: 1, rgba: vec![0; w as usize * 4] });
        let mut m = minimal();
        m["atlases"] = json!([{"file": "wide.png"}]);
        let mj = serde_json::to_vec(&m).unwrap();
        let r = load(&zip::write(&[("tileset.json", &mj), ("wide.png", &img)], true));
        assert_eq!(r.value.is_some(), ok, "width {w}");
    }
    // Decoded pixels across all PNGs: 64 Mpx.
    let tall = |h: u32| encode(&Image { width: 4000, height: h, rgba: vec![0; 4000 * h as usize * 4] });
    let a = tall(8000); // 32 Mpx
    let b_ok = tall(8000); // 64 Mpx in total: allowed
    let b_over = tall(8001);
    for (b, ok) in [(&b_ok, true), (&b_over, false)] {
        let mut m = minimal();
        m["atlases"] = json!([{"file": "a.png"}, {"file": "b.png"}]);
        let mj = serde_json::to_vec(&m).unwrap();
        let r = load(&zip::write(&[("tileset.json", &mj), ("a.png", &a), ("b.png", b)], true));
        assert_eq!(r.value.is_some(), ok);
    }
    // Manifest: 4 MB, nesting 64.
    let mut m = minimal();
    m["description"] = json!("x".repeat(100));
    m["padding"] = json!("y".repeat((4 << 20) - serde_json::to_vec(&m).unwrap().len() - 14));
    let mj = serde_json::to_vec(&m).unwrap();
    assert!(mj.len() <= 4 << 20);
    // Stored, since repeated letters deflate past the ratio cap.
    assert!(load(&zip::write(&[("tileset.json", &mj), ("atlas.png", &atlas(64, 64))], false)).value.is_some());
    m["padding2"] = json!("z".repeat(64));
    let mj = serde_json::to_vec(&m).unwrap();
    assert_eq!(err_code(&zip::write(&[("tileset.json", &mj), ("atlas.png", &atlas(64, 64))], false)), "TS_TOO_LARGE");
    for (depth, ok) in [(62usize, true), (65, false)] {
        let mut m = minimal();
        let nested: Value = serde_json::from_str(&format!("{}1{}", "[".repeat(depth), "]".repeat(depth))).unwrap();
        m["deep"] = nested;
        let r = load(&package(&m, &[]));
        assert_eq!(r.value.is_some(), ok, "depth {depth}");
    }
    // Tiles: 65 536 load, 65 537 do not.
    for (n, ok) in [(65_536usize, true), (65_537, false)] {
        let mut m = minimal();
        let tiles: Vec<Value> = (0..n)
            .map(|i| json!({"key": format!("t{i}"), "role": "decor", "atlas": 0, "rect": [0, 0, 8, 8]}))
            .collect();
        m["tiles"] = Value::Array(tiles);
        let r = load(&package(&m, &[]));
        assert_eq!(r.value.is_some(), ok, "{n} tiles");
    }
}

#[test]
fn ts04_bombs_traversal_nesting() {
    // 1000:1 zip bomb: 10 MB of zeros deflates to about 10 kB.
    let zeros = vec![0u8; 10 << 20];
    assert_eq!(err_code(&package(&minimal(), &[("bomb.bin", zeros)])), "TS_ZIP_BOMB");
    // Path traversal and absolute names.
    for name in ["../evil.png", "a/../../evil", "/etc/passwd", "C:\\x.png", "a\\..\\b"] {
        let mj = serde_json::to_vec(&minimal()).unwrap();
        let bytes = zip::write(&[("tileset.json", &mj), (name, b"x")], false);
        assert_eq!(err_code(&bytes), "TS_BAD_ENTRY_NAME", "{name}");
    }
    // A long name.
    let long = "n".repeat(256);
    let mj = serde_json::to_vec(&minimal()).unwrap();
    assert_eq!(err_code(&zip::write(&[("tileset.json", &mj), (&long, b"x")], false)), "TS_BAD_ENTRY_NAME");
    // Nested ZIP, by content and by name.
    let inner = zip::write(&[("x.txt", b"hello")], false);
    assert_eq!(err_code(&package(&minimal(), &[("inner.bin", inner)])), "TS_NESTED_ARCHIVE");
    assert_eq!(err_code(&package(&minimal(), &[("more.mptiles", b"not really".to_vec())])), "TS_NESTED_ARCHIVE");
    // Not a ZIP at all; a truncated one; a flipped byte (CRC).
    assert_eq!(err_code(b"hello"), "TS_NOT_ZIP");
    let good = package(&minimal(), &[]);
    assert!(matches!(err_code(&good[..good.len() - 30]).as_str(), "TS_NOT_ZIP" | "TS_BAD_PACKAGE"));
    let stored =
        zip::write(&[("tileset.json", &serde_json::to_vec(&minimal()).unwrap()), ("atlas.png", &atlas(8, 8))], false);
    let mut bad = stored.clone();
    bad[50] ^= 0x20; // inside the manifest data
    assert_eq!(err_code(&bad), "TS_BAD_PACKAGE");
    // Missing manifest; manifest that is not JSON.
    assert_eq!(err_code(&zip::write(&[("atlas.png", &atlas(8, 8))], false)), "TS_NO_MANIFEST");
    assert_eq!(err_code(&zip::write(&[("tileset.json", b"{nope")], false)), "TS_BAD_MANIFEST");
}

#[test]
fn truncated_eocd_is_an_error_not_a_panic() {
    // The EOCD signature with less than its full 22-byte record after it, at the very start.
    for tail in 0..18 {
        let mut b = b"PK\x05\x06".to_vec();
        b.resize(4 + tail, 0);
        assert_eq!(err_code(&b), "TS_NOT_ZIP", "{} bytes", b.len());
    }
    // A complete record with no entries is an empty archive.
    let mut b = b"PK\x05\x06".to_vec();
    b.resize(22, 0);
    assert!(zip::read(&b).is_ok_and(|a| a.entries.is_empty()));
}

#[test]
fn atlas_index_past_usize_on_wasm32_is_checked_before_narrowing() {
    // 2^32 truncates to atlas 0 in a 32-bit usize. It must be "no such atlas" on every target:
    // the rect is kept as written (not dropped against atlas 0's 64 × 64 pixels).
    for atlas in [1u64, 1 << 32, (1 << 32) + 1] {
        let mut m = minimal();
        m["tiles"][0]["atlas"] = json!(atlas);
        m["tiles"][0]["rect"] = json!([128, 0, 16, 16]);
        let r = load(&package(&m, &[]));
        let ts = r.value.unwrap();
        assert_eq!(ts.tiles[0].frames, vec![[128, 0, 16, 16]], "atlas {atlas}");
        assert!(r.diags.iter().any(|d| d.code == "TS_FIELD" && d.message.contains("does not exist")), "atlas {atlas}");
        assert!(!r.diags.iter().any(|d| d.code == "TS_RECT"), "atlas {atlas}: {:?}", r.diags);
    }
}

/// Offsets of `name`'s central directory record in a package built by `zip::write`.
fn cd_record(raw: &[u8], name: &str) -> usize {
    let cd = raw.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]).unwrap();
    let mut p = u32::from_le_bytes(raw[cd + 16..cd + 20].try_into().unwrap()) as usize;
    while p < cd {
        let nlen = u16::from_le_bytes(raw[p + 28..p + 30].try_into().unwrap()) as usize;
        if &raw[p + 46..p + 46 + nlen] == name.as_bytes() {
            return p;
        }
        p += 46 + nlen;
    }
    panic!("{name} not in the central directory");
}

#[test]
fn entry_offsets_near_u32_max_are_corrupt_not_an_overflow() {
    // On wasm32 `start + csize` and `local + 4` overflowed `usize` (a trap with overflow checks)
    // before `get` could refuse them. Both must be the corrupt-package error on every target.
    let pkg = zip::write(&[("tileset.json", &serde_json::to_vec(&minimal()).unwrap()), ("x.bin", b"abc")], false);
    let rec = cd_record(&pkg, "x.bin");
    for (field, value) in [(20usize, 0xFFFF_FFFEu32), (42, 0xFFFF_FFFE), (42, 0xFFFF_FFFC)] {
        let mut raw = pkg.clone();
        raw[rec + field..rec + field + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(err_code(&raw), "TS_BAD_PACKAGE", "field {field} = {value:#x}");
    }
}

/// A mono 16-bit 44.1 kHz FLAC of `blocks` blocks of 4096 samples, each one CONSTANT subframe:
/// about 12 bytes a block however long the sound is.
fn constant_flac(blocks: u32) -> Vec<u8> {
    fn crc8(b: &[u8]) -> u8 {
        b.iter().fold(0u8, |mut c, &x| {
            c ^= x;
            for _ in 0..8 {
                c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
            }
            c
        })
    }
    fn crc16(b: &[u8]) -> u16 {
        b.iter().fold(0u16, |mut c, &x| {
            c ^= u16::from(x) << 8;
            for _ in 0..8 {
                c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 };
            }
            c
        })
    }
    let total = u64::from(blocks) * 4096;
    let mut out = b"fLaC".to_vec();
    out.extend([0x80, 0, 0, 34]); // last metadata block, STREAMINFO, 34 bytes
    out.extend(4096u16.to_be_bytes()); // min block size
    out.extend(4096u16.to_be_bytes()); // max block size
    out.extend([0; 6]); // frame sizes unknown

    // 20 bits rate, 3 bits channels - 1, 5 bits bits per sample - 1, 36 bits total samples.
    let packed = (44_100u64 << 44) | (15u64 << 36) | total;
    out.extend(packed.to_be_bytes());
    out.extend([0; 16]); // MD5 unknown
    for n in 0..blocks {
        assert!(n < 0x10000);
        // Sync, fixed block size; 4096-sample blocks at 44.1 kHz; mono, 16 bits.
        let mut f = vec![0xFF, 0xF8, 0xC9, 0x08];
        // The frame number, UTF-8 coded.
        match n {
            0..0x80 => f.push(n as u8),
            0x80..0x800 => f.extend([0xC0 | (n >> 6) as u8, 0x80 | (n & 0x3F) as u8]),
            _ => f.extend([0xE0 | (n >> 12) as u8, 0x80 | (n >> 6 & 0x3F) as u8, 0x80 | (n & 0x3F) as u8]),
        }
        f.push(crc8(&f));
        f.push(0x00); // CONSTANT subframe, no wasted bits
        f.extend(1000i16.to_be_bytes());
        f.extend(crc16(&f).to_be_bytes());
        out.extend(f);
    }
    out
}

#[test]
fn sfx_decoding_stops_at_the_sound_budget() {
    let budget = mpe_tileset::manifest::SFX_MAX_DECODED_SAMPLES;
    let short = constant_flac(4); // 16 384 samples: well inside the budget
    let long_blocks = (2 * budget / 4096) as u32; // twice the budget, in about 25 kB
    let long = constant_flac(long_blocks);
    assert!(long.len() < 32 << 10);
    // The stream is valid: the song decoder reads every sample of it.
    let full = mpe_ingest::decode::decode(&long, Some("flac")).unwrap();
    assert!(!full.too_long && full.pcm.data.len() as u64 == 2 * budget);
    // The capped decode stops before the PCM passes the budget.
    let capped = mpe_ingest::decode::decode_capped(&long, Some("flac"), budget).unwrap();
    assert!(capped.too_long && capped.pcm.data.len() as u64 <= budget);

    let mut m = minimal();
    m["sfx"] = json!({"jump": "sfx/short.flac", "land": "sfx/long.flac"});
    let r = load(&zip::write(
        &[
            ("tileset.json", &serde_json::to_vec(&m).unwrap()),
            ("atlas.png", &atlas(64, 64)),
            ("sfx/short.flac", &short),
            ("sfx/long.flac", &long),
        ],
        false,
    ));
    let ts = r.value.expect("an oversized sound is a warning, not an error");
    assert!(ts.sfx.contains_key("jump"), "{:?}", r.diags);
    assert!(!ts.sfx.contains_key("land"), "the oversized sound is silent");
    let bad: Vec<_> = r.diags.iter().filter(|d| d.code == "TS_BAD_SOUND").collect();
    assert_eq!(bad.len(), 1, "{:?}", r.diags);
    assert_eq!(bad[0].level, Level3::Warning);
    assert!(bad[0].message.contains("long.flac") && bad[0].message.contains(&budget.to_string()), "{:?}", bad[0]);
}

#[test]
fn skin_rejects_grid_values_that_do_not_fit_before_decoding() {
    // width 2^32 + 1 narrowed to 1: the one-cell RLE decoded as a 1 × 1 grid while the
    // layers were sized from the JSON width. Each value must be refused as it is.
    let ts = load(&default_pkg()).value.unwrap();
    let rle = Grid::new(1, 1, 0).encode_rle();
    for (w, h, o) in [((1u64 << 32) + 1, 1u64, 0i64), (1, (1 << 32) + 1, 0), (1, 1, 1 << 32), (1, 1, -(1 << 32))] {
        let lv = json!({"schema": "mpe.level/1", "level_key": "sha256:00",
                        "grid": {"width": w, "height": h, "origin_ty": o, "rle": rle}, "zones": []});
        let r = skin(&lv, &ts);
        assert!(r.value.is_none(), "{w} × {h} at {o}");
        assert_eq!(codes(&r.diags, Level3::Error), vec!["SKIN_BAD_LEVEL"], "{w} × {h} at {o}");
    }
    // The same one-cell grid with honest values still skins.
    let lv = json!({"schema": "mpe.level/1", "level_key": "sha256:00",
                    "grid": {"width": 1, "height": 1, "origin_ty": 0, "rle": rle}, "zones": []});
    let s = skin(&lv, &ts).value.expect("skins");
    assert_eq!((s["width"].as_u64(), s["height"].as_u64()), (Some(1), Some(1)));
}

#[test]
fn ts05_malformed_fields_warn() {
    let mut m = minimal();
    m["tiles"][0]["rect"] = json!([60, 60, 16, 16]); // past the 64×64 atlas: clipped
    m["tiles"][1]["rect"] = json!([100, 0, 16, 16]); // outside: dropped
    m["tiles"][2]["anim"] = json!("wobble");
    m["tiles"].as_array_mut().unwrap().push(json!({"key": "BAD KEY", "role": "decor"}));
    m["tiles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key": "glow", "role": "decor", "rect": [0, 0, 8, 8], "sparkle": 3}));
    m["zones"] = json!({"x": {"tint": "red", "min_intensity": 5000}});
    m["tile_px"] = json!(1000);
    m["future_field"] = json!({"a": 1});
    m.as_object_mut().unwrap().remove("license");
    m["physics"]["gravity_up_tps2"] = json!(48);
    m["physics"]["coyote_ms"] = json!("100000");
    m["atlases"][0]["sha256"] = json!("sha256:0000000000000000000000000000000000000000000000000000000000000000");
    m["sfx"] = json!({"jump": "nope.wav", "land": "noise.wav"});
    let r = load(&package(&m, &[("noise.wav", b"RIFF....garbage".to_vec())]));
    let ts = r.value.expect("still loads");
    let w = codes(&r.diags, Level3::Warning);
    let i = codes(&r.diags, Level3::Info);
    for c in
        ["TS_RECT", "TS_FIELD", "TS_NO_LICENSE", "TS_CHECKSUM", "TS_MISSING_FILE", "TS_BAD_SOUND", "TS_MISSING_ROLE"]
    {
        assert!(w.contains(&c.to_string()), "missing {c} in {w:?}");
    }
    assert!(w.contains(&"PHY_CLAMPED".to_string()) || w.contains(&"PHY_OUT_OF_RANGE".to_string()), "{w:?}");
    assert!(i.contains(&"TS_UNKNOWN_FIELD".to_string()));
    assert!(codes(&r.diags, Level3::Error).is_empty());
    assert_eq!(ts.tile_px, 16);
    let ground = ts.tile("ground").unwrap();
    assert_eq!(ground.frames, vec![[60, 60, 4, 4]]);
    assert!(ts.tile("spikes").unwrap().frames.is_empty());
    assert!(ts.tile("glow").is_some());
    // Missing roles each give a warning that names the role.
    let roles: Vec<&str> = r.diags.iter().filter(|d| d.code == "TS_MISSING_ROLE").map(|d| d.message.as_str()).collect();
    assert!(roles.iter().any(|m| m.contains("hazard")) && roles.iter().any(|m| m.contains("goal")), "{roles:?}");
}

fn grid(rows: &[&str]) -> Grid {
    // rows[0] is the top row.
    let h = rows.len() as u32;
    let w = rows[0].len() as u32;
    let mut g = Grid::new(w, h, 0);
    for (r, line) in rows.iter().enumerate() {
        for (c, ch) in line.chars().enumerate() {
            let code = match ch {
                '#' => SOLID,
                '=' => ONE_WAY,
                '^' => HAZARD,
                _ => continue,
            };
            g.set(c as i64, (h as usize - 1 - r) as i64, code);
        }
    }
    g
}

#[test]
fn ts06_autotile_masks() {
    assert_eq!(masks(Mode::Bitmask4).len(), 16);
    assert_eq!(masks(Mode::Blob47).len(), 47);
    let g = grid(&["....", ".##.", ".###", "####"]);
    // (col, ty) with ty counted from the bottom row 0.
    let b4 = |c, t| mask(&g, c, t, Mode::Bitmask4);
    assert_eq!(b4(1, 2), 2 | 4); // E, S
    assert_eq!(b4(2, 2), 4 | 8); // S, W
    assert_eq!(b4(3, 1), 2 | 4 | 8); // E is past the right edge, which matches; N is empty
    assert_eq!(b4(0, 0), 2 | 4 | 8); // left edge and below the grid match; N is empty
    assert_eq!(b4(0, 1), 8); // empty cell: matches nothing inside the grid, only the left edge
    let bl = |c, t| mask(&g, c, t, Mode::Blob47);
    assert_eq!(bl(2, 1), 1 | 4 | 16 | 64 | 8 | 32 | 128); // N E S W, SE SW NW (NE empty)
    assert_eq!(bl(1, 2), 4 | 16 | 8); // E S and SE
                                      // Every reduced blob mask is reachable from a 3×3 neighbourhood: 47 distinct.
    let mut seen = std::collections::BTreeSet::new();
    for bits in 0u32..256 {
        let mut g = Grid::new(3, 3, 0);
        g.set(1, 1, SOLID);
        let pos = [(1, 2), (2, 2), (2, 1), (2, 0), (1, 0), (0, 0), (0, 1), (0, 2)];
        for (i, (c, t)) in pos.iter().enumerate() {
            if bits >> i & 1 == 1 {
                g.set(*c, *t, SOLID);
            }
        }
        // Interior cell of a 3×3 grid: nothing outside is looked at.
        seen.insert(mask(&g, 1, 1, Mode::Blob47));
    }
    assert_eq!(seen.len(), 47);
    // One-way cells match only one-way cells.
    let g2 = grid(&["==#"]);
    assert_eq!(mask(&g2, 1, 0, Mode::Bitmask4), 8 | 4); // W one-way, below matches; E is solid: no
}

fn level_with_zones(zones: Value) -> Value {
    let g = grid(&["........", "........", "........", "##..####", "########"]);
    json!({
        "schema": "mpe.level/1",
        "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": zones,
    })
}

#[test]
fn ts07_zone_selection() {
    let mut m = minimal();
    m["zones"] = json!({
        "default": {"background": "sky"},
        "calm": {"labels": ["A", "verse"], "min_intensity": 0},
        "loud": {"labels": ["A"], "min_intensity": 600},
        "loud2": {"labels": ["A"], "min_intensity": 600},
        "b_only": {"labels": ["B"], "min_intensity": 300},
    });
    let ts = load(&package(&m, &[])).value.unwrap();
    use mpe_tileset::skin::pick_zone;
    assert_eq!(pick_zone(&ts, "A", None, 100), Some("calm"));
    assert_eq!(pick_zone(&ts, "A", None, 600), Some("loud")); // tie with loud2: byte order
    assert_eq!(pick_zone(&ts, "A", None, 1000), Some("loud"));
    assert_eq!(pick_zone(&ts, "B", None, 200), Some("default")); // below min_intensity
    assert_eq!(pick_zone(&ts, "B", None, 300), Some("b_only"));
    assert_eq!(pick_zone(&ts, "Z", Some("verse"), 0), Some("calm")); // function guess
    assert_eq!(pick_zone(&ts, "Z", None, 0), Some("default"));
    m["zones"].as_object_mut().unwrap().remove("default");
    let ts = load(&package(&m, &[])).value.unwrap();
    assert_eq!(pick_zone(&ts, "Z", None, 0), None);
    // Zone-only tiles appear only in their zone.
    let mut m = minimal();
    m["zones"] = json!({"x": {"labels": ["B"]}});
    m["tiles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key": "ground_x", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16], "zone": "x"}));
    let ts = load(&package(&m, &[])).value.unwrap();
    let lv = level_with_zones(json!([
        {"tx0": 0, "tx1": 4, "section": 0, "label": "A", "intensity": 0},
        {"tx0": 4, "tx1": 8, "section": 1, "label": "B", "intensity": 0},
    ]));
    let s = skin(&lv, &ts).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
    let bottom: Vec<&str> = col[..8].iter().map(|&i| pal[i as usize].as_str()).collect();
    assert_eq!(&bottom[..4], &["ground"; 4]);
    assert_eq!(&bottom[4..], &["ground_x"; 4]);
}

fn decor_tileset(example: Option<Value>) -> mpe_tileset::Tileset {
    let mut m = minimal();
    let t = m["tiles"].as_array_mut().unwrap();
    t.push(json!({"key": "tuft", "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16], "anchor": "on_ground", "weight": 400}));
    t.push(json!({"key": "cloud", "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16], "anchor": "background", "weight": 50}));
    t.push(json!({"key": "vine", "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16], "anchor": "under_ceiling"}));
    if let Some(e) = example {
        m["decor_example"] = e;
    }
    load(&package(&m, &[])).value.unwrap()
}

fn long_level() -> Value {
    // A generated level from the corpus fixtures.
    let fx = |n: &str| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(format!("{}/../../corpus/fixtures/{n}.json", env!("CARGO_MANIFEST_DIR"))).unwrap(),
        )
        .unwrap()
    };
    let (b, s) = (fx("beats_click_120"), fx("structure_ABABCB"));
    let p = mpe_physics::PhysicsProfile::from_artifact(&fx("physics_default")).unwrap();
    let pid = p.id();
    let rules = mpe_gen::TileRules::default_for(&pid);
    let params = mpe_gen::GenParams::with(3, 0);
    let out = mpe_gen::generate(&mpe_gen::GenInput {
        beats: &b,
        beats_id: b["id"].as_str().unwrap(),
        structure: &s,
        structure_id: s["id"].as_str().unwrap(),
        override_id: None,
        physics: &p,
        physics_id: &pid,
        rules: &rules,
        params: &params,
        check_softlocks: true,
        transfer: None,
    });
    out.value.unwrap().level
}

#[test]
fn ts08_decor_wfc() {
    let lv = long_level();
    let ex = json!({"width": 4, "height": 5, "cells": [
        "ground", "ground", "ground", "ground",
        "tuft", "", "tuft", "tuft",
        "", "", "", "",
        "", "cloud", "cloud", "",
        "", "", "", ""]});
    let ts = decor_tileset(Some(ex));
    let a = skin(&lv, &ts);
    let b = skin(&lv, &ts);
    assert_eq!(a.value, b.value, "deterministic");
    let s = a.value.unwrap();
    assert!(codes(&a.diags, Level3::Warning).is_empty(), "{:?}", a.diags);
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    let dec = mpe_tileset::skin::unrle(s["decor"].as_str().unwrap()).unwrap();
    let w = s["width"].as_u64().unwrap() as usize;
    let g = mpe_core::grid::decode_rle(
        w as u32,
        s["height"].as_u64().unwrap() as u32,
        0,
        lv["grid"]["rle"].as_str().unwrap(),
    )
    .unwrap();
    let mut n_tuft = 0;
    for (i, &k) in dec.iter().enumerate() {
        let key = pal[k as usize].as_str();
        let (c, t) = ((i % w) as i64, (i / w) as i64);
        if key.is_empty() {
            continue;
        }
        assert_eq!(g.get(c, t), 0, "decor on a collision cell");
        match key {
            "tuft" => {
                n_tuft += 1;
                assert!(matches!(g.get(c, t - 1), SOLID | ONE_WAY), "tuft not on ground");
                // Example: above a tuft only cloud-free empty; right of a tuft: "" or tuft.
            }
            "vine" => panic!("vine is not in the example, so it never appears"),
            _ => {}
        }
        // Horizontal pairs inside one zone must appear in the example.
        if c + 1 < w as i64 && g.get(c + 1, t) == 0 {
            let r = pal[dec[i + 1] as usize].as_str();
            let ok = matches!((key, r), ("tuft", "tuft") | ("tuft", "") | ("cloud", "cloud") | ("cloud", ""));
            let boundary = s["zones"].as_array().unwrap().iter().any(|z| z["tx1"].as_i64() == Some(c + 1));
            assert!(ok || boundary, "{key} next to {r:?} at {c},{t}");
        }
    }
    assert!(n_tuft > 0);
    // Changing only art (another atlas rect) leaves the level's collision skin the same.
    // Contradiction: an example with no pair at all leaves every cell without a neighbour.
    let bad = json!({"width": 1, "height": 1, "cells": ["tuft"]});
    let ts = decor_tileset(Some(bad));
    assert!(ts.decor_example.is_some());
    let r = skin(&lv, &ts);
    let fb = r.diags.iter().filter(|d| d.code == "SKIN_FALLBACK").count();
    assert_eq!(fb, lv["zones"].as_array().unwrap().len());
    let s = r.value.unwrap();
    assert!(mpe_tileset::skin::unrle(s["decor"].as_str().unwrap()).unwrap().iter().all(|&k| k == 0));
    // Without an example every decor tile may sit anywhere its anchor allows.
    let s = skin(&lv, &decor_tileset(None)).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    assert!(pal.contains(&"vine".to_string()) || pal.contains(&"cloud".to_string()));
}

#[test]
fn ts10_hash_checked_import() {
    let pkg = default_pkg();
    let sha = mpe_core::sha256_hex(&pkg);
    let ok = load_expecting(&pkg, &format!("sha256:{sha}"));
    assert!(ok.value.is_some());
    let mut tampered = pkg.clone();
    let n = tampered.len();
    tampered[n / 2] ^= 1;
    let r = load_expecting(&tampered, &format!("sha256:{sha}"));
    assert!(r.value.is_none());
    assert_eq!(codes(&r.diags, Level3::Warning), vec!["TS_HASH_MISMATCH"]);
}

#[test]
fn default_tileset_is_packed_from_its_folder() {
    // assets/tilesets/default.mptiles must be `pack-tileset` of assets/tilesets/default.
    let dir = format!("{}/../../assets/tilesets/default", env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    fn walk(d: &std::path::Path, base: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut es: Vec<_> = std::fs::read_dir(d).unwrap().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                let rel: Vec<String> = p
                    .strip_prefix(base)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into())
                    .collect();
                out.push((rel.join("/"), std::fs::read(&p).unwrap()));
            }
        }
    }
    walk(std::path::Path::new(&dir), std::path::Path::new(&dir), &mut files);
    let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    assert_eq!(zip::write(&refs, true), default_pkg(), "re-run pack-tileset");
}

/// GEN-02: two tilesets with the same physics and rules but different art give the same level.
#[test]
fn gen02_art_does_not_change_the_level() {
    let base = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/tilesets/default.mptiles")).unwrap();
    let ar = zip::read(&base).unwrap();
    let mut m: Value = serde_json::from_slice(&ar.entries["tileset.json"]).unwrap();
    m["name"] = json!("Inverted");
    let mj = serde_json::to_vec(&m).unwrap();
    let mut budget = 64_000_000u64;
    let mut img = mpe_tileset::image::decode(&ar.entries["atlas.png"], &mut budget).unwrap().unwrap();
    for px in img.rgba.chunks_mut(4) {
        for c in &mut px[..3] {
            *c = 255 - *c;
        }
    }
    let atlas = encode(&img);
    let mut entries: Vec<(&str, &[u8])> = vec![("tileset.json", &mj), ("atlas.png", &atlas)];
    for name in &ar.order {
        if name != "tileset.json" && name != "atlas.png" {
            entries.push((name, &ar.entries[name]));
        }
    }
    let other = zip::write(&entries, true);
    let a = load(&base).value.unwrap();
    let b = load(&other).value.unwrap();
    assert_ne!(a.package_sha256, b.package_sha256);
    let fx = |n: &str| -> Value {
        let p = format!("{}/../../corpus/fixtures/{n}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    };
    let (beats, st) = (fx("beats_click_120"), fx("structure_ABABCB"));
    let level = |ts: &mpe_tileset::Tileset| {
        let params = mpe_gen::GenParams::with(3, 0);
        let o = mpe_gen::generate(&mpe_gen::GenInput {
            beats: &beats,
            beats_id: beats["id"].as_str().unwrap(),
            structure: &st,
            structure_id: st["id"].as_str().unwrap(),
            override_id: None,
            physics: &ts.physics,
            physics_id: &ts.physics_id,
            rules: &ts.rules,
            params: &params,
            check_softlocks: true,
            transfer: None,
        })
        .value
        .unwrap();
        mpe_core::content_id(&o.level).unwrap()
    };
    assert_eq!(level(&a), level(&b));
}

#[test]
fn section_boundary_contradiction_falls_back() {
    // "a" may only sit next to "a" across, and only in zone z1 (the first section). When the
    // first section ends in "a", nothing may follow it in the second: that is a contradiction,
    // not a quiet empty cell beside "a".
    let mut m = minimal();
    m["zones"] = json!({"z1": {"labels": ["A"]}});
    m["tiles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key": "a", "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16], "zone": "z1", "weight": 1000}));
    m["decor_example"] = json!({"width": 2, "height": 2, "cells": ["a", "a", "", ""]});
    let ts = load(&package(&m, &[])).value.unwrap();
    let g = Grid::new(3, 1, 0);
    let (mut ended_in_a, mut ended_empty) = (0, 0);
    for seed in 0..32 {
        let lv = json!({
            "schema": "mpe.level/1",
            "level_key": format!("sha256:{seed:02x}"),
            "grid": {"width": 3, "height": 1, "origin_ty": 0, "rle": g.encode_rle()},
            "zones": [
                {"tx0": 0, "tx1": 2, "section": 0, "label": "A", "intensity": 0},
                {"tx0": 2, "tx1": 3, "section": 1, "label": "B", "intensity": 0},
            ],
        });
        let r = skin(&lv, &ts);
        let s = r.value.unwrap();
        let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
        let dec = mpe_tileset::skin::unrle(s["decor"].as_str().unwrap()).unwrap();
        let keys: Vec<&str> = dec.iter().map(|&k| pal[k as usize].as_str()).collect();
        let fb: Vec<&str> = r.diags.iter().filter(|d| d.code == "SKIN_FALLBACK").map(|d| d.message.as_str()).collect();
        assert_eq!(keys[2], "", "a never appears outside z1");
        if keys[1] == "a" {
            ended_in_a += 1;
            assert!(fb.len() == 1 && fb[0].contains("columns 2..3"), "seed {seed}: {keys:?} {fb:?}");
        } else {
            ended_empty += 1;
            assert!(fb.is_empty(), "seed {seed}: {keys:?} {fb:?}");
        }
    }
    assert!(ended_in_a > 0 && ended_empty > 0, "{ended_in_a} {ended_empty}");
}

#[test]
fn missing_collision_roles_take_the_default_art() {
    // a tileset with no hazard art that allows no hazards, showing a level made with other rules
    // (a shared level): its hazard cells used to stay palette 0, invisible but lethal
    let mut m = minimal();
    m["tiles"].as_array_mut().unwrap().retain(|t| t["role"] != "hazard");
    m["generation"] = json!({"allow_hazards": false});
    let mut ts = load(&package(&m, &[])).value.unwrap();
    let g = grid(&["........", "...=....", "..^^.^..", "########"]);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let keys = |ts: &mpe_tileset::Tileset| -> Vec<String> {
        let s = skin(&lv, ts).value.unwrap();
        let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
        let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
        col.iter().map(|&i| pal[i as usize].clone()).collect()
    };
    // row 1 (from the bottom) holds the hazards, row 2 the one-way
    let before = keys(&ts);
    assert_eq!(before[8 + 2], "");
    let base = load(&default_pkg()).value.unwrap();
    let filled = ts.fill_missing_roles(&base);
    assert_eq!(filled, vec![mpe_tileset::Role::Oneway, mpe_tileset::Role::Hazard]);
    let after = keys(&ts);
    for (i, code) in [(8 + 2, HAZARD), (8 + 3, HAZARD), (8 + 5, HAZARD), (16 + 3, ONE_WAY)] {
        let t = ts.tile(&after[i]).unwrap_or_else(|| panic!("cell {i} has no tile: {after:?}"));
        let role = if code == HAZARD { mpe_tileset::Role::Hazard } else { mpe_tileset::Role::Oneway };
        assert_eq!(t.role, role);
        assert!(!t.frames.is_empty());
        assert!(ts.atlases[t.atlas as usize].is_some(), "the default atlas is appended");
    }
    // the tileset's own art stays: ground is still its own
    assert_eq!(after[0], "ground");
    assert_eq!(&after[..8], &before[..8]);
    // a tileset that covers every collision role is left as it is
    let mut d = load(&default_pkg()).value.unwrap();
    let n = d.tiles.len();
    assert!(d.fill_missing_roles(&base).is_empty());
    assert_eq!(d.tiles.len(), n);
}

fn has_image(ts: &mpe_tileset::Tileset, t: &mpe_tileset::Tile) -> bool {
    !t.frames.is_empty() && ts.atlases.get(t.atlas as usize).is_some_and(|a| a.is_some())
}

#[test]
fn collision_tiles_without_an_atlas_image_take_the_default_art() {
    // hazard art with a valid rect on an atlas that is not in the package, or does not decode:
    // the tile keeps its rect but has no image, so its cells used to get a palette key with
    // nothing to draw instead of the default art
    let g = grid(&["........", "..^^.^..", "########"]);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    for extra in [vec![], vec![("broken.png", b"not a png".to_vec())]] {
        let mut m = minimal();
        m["atlases"].as_array_mut().unwrap().push(json!({"file": "broken.png"}));
        m["tiles"][1]["atlas"] = json!(1);
        let bytes = package(&m, &extra);
        let r = load(&bytes);
        let ts = r.value.unwrap();
        let spikes = ts.tile("spikes").unwrap();
        assert!(!spikes.frames.is_empty() && ts.atlases[1].is_none());
        assert!(!has_image(&ts, spikes) && has_image(&ts, ts.tile("ground").unwrap()));
        assert!(!ts.drawable(spikes) && ts.drawable(ts.tile("ground").unwrap()));
        let missing: Vec<&str> =
            r.diags.iter().filter(|d| d.code == "TS_MISSING_ROLE").map(|d| d.message.as_str()).collect();
        assert!(missing.iter().any(|m| m.contains("hazard")), "{missing:?}");
        assert!(mpe_tileset::skin::role_tile(&ts, mpe_tileset::Role::Hazard, None).is_none());

        let s = mpe_tileset::skin::skin_package(&lv, &bytes, &default_pkg()).value.unwrap();
        let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
        let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
        let keys: Vec<&str> = col.iter().map(|&i| pal[i as usize].as_str()).collect();
        // row 1 (from the bottom) holds the hazards; the ground keeps its own art
        let mut filled = ts.clone();
        let roles = filled.fill_missing_roles(&load(&default_pkg()).value.unwrap());
        assert_eq!(roles, vec![mpe_tileset::Role::Oneway, mpe_tileset::Role::Hazard]);
        for i in [8 + 2, 8 + 3, 8 + 5] {
            assert!(keys[i].starts_with(mpe_tileset::Tileset::FILL_PREFIX), "cell {i}: {keys:?}");
            let t = filled.tile(keys[i]).unwrap();
            assert!(t.role == mpe_tileset::Role::Hazard && has_image(&filled, t), "cell {i}: {keys:?}");
        }
        assert_eq!(keys[0], "ground");
    }
}

#[test]
fn a_tile_naming_no_atlas_stays_undrawable_after_the_default_atlases_are_appended() {
    // spikes name atlas 1 in a package with one atlas: appending the default atlases must not
    // make index 1 resolve to the default art, whose rects it was never clipped against
    let g = grid(&["........", "..^^.^..", "########"]);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let mut m = minimal();
    m["tiles"][1]["atlas"] = json!(1);
    let bytes = package(&m, &[]);
    let mut ts = load(&bytes).value.unwrap();
    assert!(!ts.drawable(ts.tile("spikes").unwrap()));
    let roles = ts.fill_missing_roles(&load(&default_pkg()).value.unwrap());
    assert!(roles.contains(&mpe_tileset::Role::Hazard));
    assert!(ts.atlases.len() > 1);
    assert!(!ts.drawable(ts.tile("spikes").unwrap()), "still names no atlas");
    let s = mpe_tileset::skin::skin_package(&lv, &bytes, &default_pkg()).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
    for i in [8 + 2, 8 + 3, 8 + 5] {
        let k = &pal[col[i] as usize];
        assert!(k.starts_with(mpe_tileset::Tileset::FILL_PREFIX), "cell {i}: {k}");
    }
}

#[test]
fn autotile_variants_without_art_fall_back_to_the_base_tile() {
    // every ground variant names a tile on an atlas that does not decode: the cells use the
    // drawable base tile instead of invisible variants
    let g = grid(&["........", "..##....", "########"]);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let mut m = minimal();
    m["atlases"].as_array_mut().unwrap().push(json!({"file": "broken.png"}));
    let mut map = serde_json::Map::new();
    for mask in 0..16 {
        map.insert(mask.to_string(), json!("ground_v"));
    }
    m["tiles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key": "ground_v", "role": "solid", "atlas": 1, "rect": [0, 0, 16, 16]}));
    m["autotile"] = json!({"ground": {"mode": "bitmask4", "map": map}});
    let bytes = package(&m, &[("broken.png", b"not a png".to_vec())]);
    let ts = load(&bytes).value.unwrap();
    assert!(!ts.drawable(ts.tile("ground_v").unwrap()) && ts.drawable(ts.tile("ground").unwrap()));
    for s in
        [skin(&lv, &ts).value.unwrap(), mpe_tileset::skin::skin_package(&lv, &bytes, &default_pkg()).value.unwrap()]
    {
        let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
        let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
        for (i, &c) in col.iter().enumerate().filter(|(_, &c)| c != 0) {
            assert_eq!(pal[c as usize], "ground", "cell {i}");
        }
        assert_eq!(col.iter().filter(|&&c| c != 0).count(), 10);
    }
}

#[test]
fn autotile_variants_made_for_another_zone_stay_in_that_zone() {
    // An unzoned ground tile whose group maps every mask to a night-only variant: the night
    // section gets the variant and the day section keeps the base tile (11 sec 6).
    let mut m = minimal();
    m["zones"] = json!({"night": {"labels": ["B"]}});
    let mut map = serde_json::Map::new();
    for mask in 0..16 {
        map.insert(mask.to_string(), json!("ground_night"));
    }
    m["tiles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"key": "ground_night", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16], "zone": "night"}));
    m["autotile"] = json!({"ground": {"mode": "bitmask4", "map": map}});
    let ts = load(&package(&m, &[])).value.unwrap();
    let lv = level_with_zones(json!([
        {"tx0": 0, "tx1": 4, "section": 0, "label": "A", "intensity": 0},
        {"tx0": 4, "tx1": 8, "section": 1, "label": "B", "intensity": 0},
    ]));
    let s = skin(&lv, &ts).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
    let bottom: Vec<&str> = col[..8].iter().map(|&i| pal[i as usize].as_str()).collect();
    assert_eq!(&bottom[..4], &["ground"; 4]);
    assert_eq!(&bottom[4..], &["ground_night"; 4]);
}

#[test]
fn filled_roles_do_not_replace_the_packages_own_autotile_groups() {
    // the solid art is missing, and the hazard uses a group named like the default ground's
    // copy: filling the solid role must not overwrite it, or hazards would draw as ground
    let g = grid(&["........", "..^^.^..", "########"]);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let mut m = minimal();
    m["atlases"].as_array_mut().unwrap().push(json!({"file": "broken.png"}));
    m["tiles"][0]["atlas"] = json!(1);
    let group = format!("{}ground", mpe_tileset::Tileset::FILL_PREFIX);
    m["tiles"][1]["autotile"] = json!(group);
    let mut map = serde_json::Map::new();
    for mask in 0..16 {
        map.insert(mask.to_string(), json!("spikes"));
    }
    m["autotile"] = json!({ group.clone(): {"mode": "bitmask4", "map": map} });
    // a tile named like a copied default tile keeps its own art as well
    m["tiles"].as_array_mut().unwrap().push(
        json!({"key": format!("{}ground", mpe_tileset::Tileset::FILL_PREFIX), "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16]}),
    );
    let bytes = package(&m, &[("broken.png", b"not a png".to_vec())]);
    let mut ts = load(&bytes).value.unwrap();
    let own = ts.autotile[&group].clone();
    let roles = ts.fill_missing_roles(&load(&default_pkg()).value.unwrap());
    assert!(roles.contains(&mpe_tileset::Role::Solid), "{roles:?}");
    assert_eq!(ts.autotile[&group].map, own.map, "the package's group is kept");
    let mut keys: Vec<&str> = ts.tiles.iter().map(|t| t.key.as_str()).collect();
    keys.sort();
    let n = keys.len();
    keys.dedup();
    assert_eq!(keys.len(), n, "tile keys stay unique");
    let s = mpe_tileset::skin::skin_package(&lv, &bytes, &default_pkg()).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    let col = mpe_tileset::skin::unrle(s["collision"].as_str().unwrap()).unwrap();
    for i in [8 + 2, 8 + 3, 8 + 5] {
        assert_eq!(pal[col[i] as usize], "spikes", "cell {i}");
    }
    for i in 0..8 {
        let k = &pal[col[i] as usize];
        let t = ts.tile(k).unwrap();
        assert!(t.role == mpe_tileset::Role::Solid && ts.drawable(t), "cell {i}: {k}");
    }
}

#[test]
fn a_huge_imported_grid_is_refused_before_decoding() {
    // 1 000 000 × 2 000 empty cells: a valid RLE of about 10 KB that would take about 18 GB to
    // skin
    fn leb(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                break;
            }
            out.push(b | 0x80);
        }
    }
    let (w, h) = (1_000_000u64, 2_000u64);
    let mut raw = Vec::new();
    for _ in 0..h {
        leb(0, &mut raw);
        leb(w, &mut raw);
    }
    fn b64(raw: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in raw.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for (i, sh) in [18, 12, 6, 0].into_iter().enumerate() {
                out.push(if i <= c.len() { A[(n >> sh & 63) as usize] as char } else { '=' });
            }
        }
        out
    }
    let rle = b64(&raw);
    assert!(rle.len() < 16_000);
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": w, "height": h, "origin_ty": 0, "rle": rle},
        "zones": [],
    });
    let ts = load(&package(&minimal(), &[])).value.unwrap();
    let t0 = std::time::Instant::now();
    let r = skin(&lv, &ts);
    assert!(r.value.is_none() && r.diags.iter().any(|d| d.code == "SKIN_TOO_LARGE"), "{:?}", r.diags);
    let r = mpe_tileset::skin::skin_package(&lv, &package(&minimal(), &[]), &default_pkg());
    assert!(r.value.is_none() && r.diags.iter().any(|d| d.code == "SKIN_TOO_LARGE"), "{:?}", r.diags);
    assert!(t0.elapsed().as_secs() < 5);
    // the largest grid the generator can make still skins
    let cells = mpe_core::grid::MAX_LEVEL_CELLS;
    let (w, h) = (cells / 32, 32u64);
    let mut raw = Vec::new();
    for _ in 0..h {
        leb(0, &mut raw);
        leb(w, &mut raw);
    }
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": w, "height": h, "origin_ty": 0,
                 "rle": b64(&raw)},
        "zones": [],
    });
    assert!(skin(&lv, &ts).value.is_some());
}

#[test]
fn feel_of_an_extreme_accepted_physics_block_does_not_overflow() {
    // an accepted block: terminal fall clamps to 1 unit/tick and run speed to its cap, so the full
    // jump is airborne about 655 million ticks and air × run speed × 1000 passed i64::MAX
    let mut m = minimal();
    m["physics"] = json!({"schema": "mpe.physics-spec/1", "jump_height_tiles": "10000",
                          "max_fall_tps": "0", "run_speed_tps": "1000000000000"});
    let r = load(&package(&m, &[]));
    let ts = r.value.expect("loads with warnings");
    assert_eq!((ts.physics.max_fall, ts.physics.run_speed), (1, 16_777_216));
    let report = ts.summary(&r.diags);
    let feel = &report["feel"];
    let air = 655_367_003i128;
    assert_eq!(mpe_tileset::manifest::full_jump(&ts.physics).map(|j| j.1), Some(air), "the worked-out landing agrees");
    let want = air * i128::from(ts.physics.run_speed) * 1000 / i128::from(mpe_core::U);
    assert_eq!(feel["jump_distance_milli_tiles"].as_i64().map(i128::from), Some(want), "{feel}");
    assert_eq!(feel["air_time_ms"].as_i64(), Some((air * 1000 / 240) as i64), "{feel}");
}

#[test]
fn diagnostics_stop_at_the_limit_with_a_count_of_the_rest() {
    // 5 000 bad mask keys: the first MAX_DIAGNOSTICS warnings are kept, then one note says how
    // many more there were (11 sec 8, SPEC-NOTES 45l).
    use mpe_tileset::manifest::MAX_DIAGNOSTICS;
    let mut m = minimal();
    let keys: serde_json::Map<String, Value> = (0..5000).map(|i| (format!("k{i}"), json!("ground"))).collect();
    m["autotile"] = json!({"ground": {"mode": "bitmask4", "map": Value::Object(keys)}});
    let r = load(&package(&m, &[]));
    assert!(r.value.is_some());
    assert_eq!(r.diags.len(), MAX_DIAGNOSTICS + 1);
    let last = r.diags.last().unwrap();
    assert_eq!(last.code, "TS_TOO_MANY_DIAGNOSTICS");
    let more: usize = last.message.split(' ').next().unwrap().parse().unwrap();
    assert!(MAX_DIAGNOSTICS + more >= 5000 && more < 5000, "{}", last.message);
}

#[test]
fn skinning_resolves_collision_art_once_per_zone_and_role() {
    // 40 000 solid tiles made for a zone the level never uses, listed before the one unzoned
    // ground tile, and a level of 200 000 solid cells: looking the base tile up for every cell
    // walked the whole tile list each time (8 * 10^9 tile visits). Resolved once per zone and
    // role, skinning takes a moment (11 sec 8).
    let mut m = minimal();
    let tiles = m["tiles"].as_array_mut().unwrap();
    let ground = tiles.remove(0);
    let mut list: Vec<Value> = (0..40_000)
        .map(|i| json!({"key": format!("s{i}"), "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16], "zone": "elsewhere"}))
        .collect();
    list.append(tiles);
    list.push(ground);
    m["tiles"] = Value::Array(list);
    m["zones"] = json!({"elsewhere": {"labels": ["nowhere"]}});
    let ts = load(&package(&m, &[])).value.unwrap();
    let g =
        mpe_core::grid::Grid { width: 2000, height: 100, origin_ty: 0, cells: vec![mpe_core::grid::SOLID; 200_000] };
    let lv = json!({
        "schema": "mpe.level/1", "level_key": "sha256:00",
        "grid": {"width": g.width, "height": g.height, "origin_ty": 0, "rle": g.encode_rle()},
        "zones": [],
    });
    let t = std::time::Instant::now();
    let s = skin(&lv, &ts).value.unwrap();
    let took = t.elapsed();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    assert!(pal.iter().all(|k| k.is_empty() || k == "ground"), "{pal:?}");
    assert!(took.as_secs() < 10, "skinning took {took:?}");
}

#[test]
fn duplicate_tile_keys_are_found_quickly_and_only_among_kept_tiles() {
    // A duplicate keeps the first kept tile; a tile that was ignored does not claim its key.
    let mut m = minimal();
    let tiles = m["tiles"].as_array_mut().unwrap();
    tiles.push(json!({"key": "wall", "role": "nonsense", "atlas": 0, "rect": [0, 0, 16, 16]}));
    tiles.push(json!({"key": "wall", "role": "solid", "atlas": 0, "rect": [16, 0, 16, 16]}));
    tiles.push(json!({"key": "spikes", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16]}));
    let r = load(&package(&m, &[]));
    let ts = r.value.unwrap();
    let wall: Vec<_> = ts.tiles.iter().filter(|t| t.key == "wall").collect();
    assert_eq!(wall.len(), 1);
    let spikes: Vec<_> = ts.tiles.iter().filter(|t| t.key == "spikes").collect();
    assert_eq!(spikes.len(), 1);
    assert_eq!(spikes[0].role, mpe_tileset::Role::Hazard);
    let dups: Vec<_> = r.diags.iter().filter(|d| d.code == "TS_DUPLICATE_KEY").collect();
    assert_eq!(dups.len(), 1, "{dups:?}");
    assert!(dups[0].message.contains("spikes"));

    // The most tiles a package may hold, all distinct: checking each key against every earlier
    // one took about 2 * 10^9 comparisons (11 sec 8).
    use mpe_tileset::manifest::{MAX_MANIFEST, MAX_TILES};
    let mut m = minimal();
    let tiles = m["tiles"].as_array_mut().unwrap();
    let keep: Vec<Value> = std::mem::take(tiles);
    let mut list: Vec<Value> = (0..MAX_TILES - keep.len())
        .map(|i| json!({"key": format!("{i:x}"), "role": "decor", "rect": [0, 0, 16, 16]}))
        .collect();
    list.extend(keep);
    m["tiles"] = Value::Array(list);
    assert!(serde_json::to_vec(&m).unwrap().len() < MAX_MANIFEST);
    let t = std::time::Instant::now();
    let ts = load(&package(&m, &[])).value.unwrap();
    let took = t.elapsed();
    assert_eq!(ts.tiles.len(), MAX_TILES);
    assert!(took.as_secs() < 10, "loading took {took:?}");
}

#[test]
fn a_file_named_by_many_atlases_is_hashed_once() {
    // 450 atlases name one stored 32 MiB file that is not a PNG, each with a checksum that does
    // not match: every reference still warns, but the file is hashed once, not 450 times
    // (about 15 GB of hashing; 11 sec 8).
    let mut m = minimal();
    let mut atlases = vec![json!({"file": "atlas.png"})];
    atlases.extend((0..450).map(|_| json!({"file": "big.png", "sha256": format!("sha256:{}", "0".repeat(64))})));
    m["atlases"] = Value::Array(atlases);
    let mj = serde_json::to_vec(&m).unwrap();
    let png = atlas(64, 64);
    let big = vec![7u8; 32 << 20];
    let pkg = zip::write(&[("tileset.json", &mj), ("atlas.png", &png), ("big.png", &big)], false);
    let t = std::time::Instant::now();
    let r = load(&pkg);
    let took = t.elapsed();
    assert!(r.value.is_some(), "{:?}", r.diags.first());
    assert_eq!(r.diags.iter().filter(|d| d.code == "TS_CHECKSUM").count(), 450);
    assert!(took.as_secs() < 3, "loading took {took:?}");
}

#[test]
fn the_worked_out_full_jump_matches_the_jump_table() {
    // Where the table's flight lands, the worked-out apex and landing tick agree with it, over
    // profiles with every order of gravities and fall speeds (SPEC-NOTES 45r).
    use mpe_tileset::manifest::full_jump;
    let base = mpe_physics::default_profile();
    let mut rng = mpe_core::Pcg32::new(7, 11);
    let mut checked = 0;
    for i in 0..3000 {
        let mut p = base;
        p.jump_velocity = 1 + (rng.next_u32() % 4000) as i32;
        p.gravity_up = 1 + (rng.next_u32() % 300) as i32;
        p.gravity_down = 1 + (rng.next_u32() % 300) as i32;
        p.max_fall = 1 + (rng.next_u32() % 2000) as i32;
        if i % 7 == 0 {
            p.max_fall = 1 + (rng.next_u32() % 40) as i32;
        }
        let mut t = mpe_physics::JumpTable::new(&p, 8);
        let full = t.full_hold;
        let Some(air) = t.landing(full, 0) else { continue };
        let (apex, worked) = full_jump(&p).unwrap();
        assert_eq!((apex, worked), (i128::from(t.apex(full)), i128::from(air)), "{p:?}");
        checked += 1;
    }
    assert!(checked > 2500, "{checked}");
}

#[test]
fn feel_past_the_sampled_flight_is_worked_out() {
    // gravity_up 1 and a jump of 10^12 tiles rise for 2^24 ticks, past the table's 10^6 samples:
    // the report gave the sampled height and no air time or distance.
    let mut m = minimal();
    m["physics"] =
        json!({"schema": "mpe.physics-spec/1", "gravity_up_tps2": "0", "jump_height_tiles": "1000000000000"});
    let r = load(&package(&m, &[]));
    let ts = r.value.expect("loads with warnings");
    let p = ts.physics;
    let (apex, air) = mpe_tileset::manifest::full_jump(&p).unwrap();
    assert!(air > 2 * 16_777_216, "{air}");
    let feel = &ts.summary(&r.diags)["feel"];
    let milli = |n: i128, d: i64| i64::try_from(n * 1000 / i128::from(d)).unwrap_or(i64::MAX);
    assert_eq!(feel["air_time_ms"].as_i64(), Some(milli(air, 240)), "{feel}");
    assert_eq!(feel["jump_height_milli_tiles"].as_i64(), Some(milli(apex, mpe_core::U)), "{feel}");
    let dist = milli(air * i128::from(p.run_speed), mpe_core::U);
    assert_eq!(feel["jump_distance_milli_tiles"].as_i64(), Some(dist), "{feel}");
    assert!(dist > 0);
}

#[test]
fn decor_with_no_drawable_atlas_is_never_placed() {
    // A heavy background decor tile on an atlas the package does not have keeps its frames at
    // load, but has nothing to draw: decor skips it like collision and sprites do (SPEC-NOTES 45t).
    let mut m = minimal();
    let t = m["tiles"].as_array_mut().unwrap();
    t.push(json!({"key": "ghost", "role": "decor", "atlas": 5, "rect": [0, 0, 16, 16], "anchor": "background", "weight": 1000}));
    t.push(json!({"key": "cloud", "role": "decor", "atlas": 0, "rect": [0, 0, 16, 16], "anchor": "background", "weight": 50}));
    let r = load(&package(&m, &[]));
    let ts = r.value.unwrap();
    assert!(!ts.drawable(ts.tiles.iter().find(|t| t.key == "ghost").unwrap()));
    let s = skin(&long_level(), &ts).value.unwrap();
    let pal: Vec<String> = serde_json::from_value(s["palette"].clone()).unwrap();
    assert!(!pal.iter().any(|k| k == "ghost"), "{pal:?}");
    assert!(pal.iter().any(|k| k == "cloud"), "{pal:?}");
}

#[test]
fn a_level_key_that_is_not_hex_is_a_bad_level_not_a_panic() {
    // The key seeds decor placement; an imported "sha256:zz" reached `derive_seed` and panicked
    // (SPEC-NOTES 45u).
    let ts = load(&default_pkg()).value.unwrap();
    let mut lv = long_level();
    for bad in ["sha256:zz", "sha256:abc", "sha256:+f", "sha256:é0"] {
        lv["level_key"] = json!(bad);
        let r = skin(&lv, &ts);
        assert!(r.value.is_none(), "{bad}");
        assert_eq!(codes(&r.diags, Level3::Error), vec!["SKIN_BAD_LEVEL"], "{bad}");
    }
    lv["level_key"] = json!(format!("sha256:{}", "ab".repeat(32)));
    assert!(skin(&lv, &ts).value.is_some());
}
