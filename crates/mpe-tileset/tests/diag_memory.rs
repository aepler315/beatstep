//! Loading a manifest keeps its diagnostics within memory when an autotile group with a long
//! name has many bad mask keys (11 sec 8, SPEC-NOTES 45l). Its own test binary: the allocator
//! counts every allocation in the process, so no other test may run beside it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use mpe_tileset::image::{encode, Image};
use mpe_tileset::manifest::{MAX_DIAGNOSTICS, MAX_DIAGNOSTIC_TEXT};
use mpe_tileset::{load, zip};
use serde_json::{json, Map, Value};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Ordering::SeqCst) + l.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Ordering::SeqCst) + l.size();
            PEAK.fetch_max(now, Ordering::SeqCst);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size(), Ordering::SeqCst);
    }
}

#[global_allocator]
static A: Counting = Counting;

/// The package and its parsed manifest fit many times over; the 300 copies of the 1 MB group
/// name in the warnings' paths, which the load used to make, do not.
const PEAK_LIMIT: usize = 48 << 20;

#[test]
fn a_long_group_name_in_many_warnings_stays_within_memory() {
    let rgba = (0..64 * 64).flat_map(|i| [(i % 251) as u8, 40, 90, 255]).collect();
    let png = encode(&Image { width: 64, height: 64, rgba });
    // Not one letter repeated: the package must not compress like a ZIP bomb.
    let mut x = 0x2545_f491_4f6c_dd1du64;
    let name: String = (0..1 << 20)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (b'a' + (x % 26) as u8) as char
        })
        .collect();
    let mut map = Map::new();
    for i in 0..300 {
        map.insert(format!("k{i}"), json!("ground"));
    }
    let m = json!({
        "schema": "mpe.tileset/1", "id": "tiny", "name": "Tiny", "license": "CC0-1.0", "tile_px": 16,
        "atlases": [{"file": "atlas.png"}],
        "tiles": [{"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16]}],
        "autotile": {name.clone(): {"mode": "bitmask4", "map": Value::Object(map)}},
    });
    let mj = serde_json::to_vec(&m).unwrap();
    assert!(mj.len() < mpe_tileset::manifest::MAX_MANIFEST);
    let bytes = zip::write(&[("tileset.json", &mj), ("atlas.png", &png)], true);
    drop((m, mj, png, name));
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let r = load(&bytes);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    assert!(r.value.is_some(), "{:?}", r.diags.iter().map(|d| &d.code).collect::<Vec<_>>());
    assert!(peak < PEAK_LIMIT, "loading took {} MB at peak", peak >> 20);
    let bad = r.diags.iter().filter(|d| d.message.ends_with("is not a bitmask4 mask")).count();
    assert_eq!(bad, 300, "every bad key still warns");
    assert!(r.diags.len() <= MAX_DIAGNOSTICS + 1);
    for d in &r.diags {
        assert!(
            d.path.chars().count() <= MAX_DIAGNOSTIC_TEXT + 1 && d.message.chars().count() <= MAX_DIAGNOSTIC_TEXT + 1
        );
    }
}
