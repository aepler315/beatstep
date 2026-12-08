//! The tileset report's `feel` stays within memory for an accepted physics block whose jump rises
//! for 2^24 ticks (11 sec 8, SPEC-NOTES 45f). Its own test binary: the allocator counts every
//! allocation in the process, so no other test may run beside it.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use mpe_tileset::image::{encode, Image};
use mpe_tileset::{load, zip};
use serde_json::json;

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

/// Far below the 768 MiB of per-hold slots the report used to allocate; the one flight it needs
/// (a million samples, 24 MB) and the package fit.
const PEAK_LIMIT: usize = 128 << 20;

#[test]
fn feel_of_a_2_pow_24_tick_rise_stays_within_memory() {
    let rgba = (0..64 * 64).flat_map(|i| [(i % 251) as u8, 40, 90, 255]).collect();
    let png = encode(&Image { width: 64, height: 64, rgba });
    let m = json!({
        "schema": "mpe.tileset/1", "id": "tiny", "name": "Tiny", "license": "CC0-1.0", "tile_px": 16,
        "atlases": [{"file": "atlas.png"}],
        "tiles": [{"key": "ground", "role": "solid", "atlas": 0, "rect": [0, 0, 16, 16]}],
        "physics": {"schema": "mpe.physics-spec/1", "gravity_up_tps2": "0",
                    "jump_height_tiles": "1000000000000"},
    });
    let mj = serde_json::to_vec(&m).unwrap();
    let bytes = zip::write(&[("tileset.json", &mj), ("atlas.png", &png)], true);
    let r = load(&bytes);
    let ts = r.value.expect("an accepted physics block loads with warnings");
    assert_eq!(ts.physics.gravity_up, 1);
    assert_eq!(mpe_physics::full_hold_ticks(&ts.physics), 16_777_216);
    let before = LIVE.load(Ordering::SeqCst);
    PEAK.store(before, Ordering::SeqCst);
    let report = ts.summary(&r.diags);
    let peak = PEAK.load(Ordering::SeqCst) - before;
    assert!(report["feel"]["jump_height_milli_tiles"].as_i64().is_some_and(|h| h > 0), "{}", report["feel"]);
    assert!(peak < PEAK_LIMIT, "the report allocated {peak} bytes at its peak");
}
