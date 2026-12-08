//! A small, bounded ZIP reader (11 sec 1, 8.1). Entries are read into memory only; nothing is
//! written anywhere. Every resource cap is checked before the work it guards.

use mpe_core::Diag;
use std::collections::BTreeMap;

pub const MAX_PACKAGE: usize = 64 << 20;
pub const MAX_ENTRIES: usize = 4096;
pub const MAX_TOTAL: u64 = 256 << 20;
pub const MAX_ENTRY: u64 = 64 << 20;
pub const MAX_RATIO: u64 = 200;
pub const MAX_NAME: usize = 255;

const EOCD: u32 = 0x0605_4b50;
const CDIR: u32 = 0x0201_4b50;
const LOCAL: u32 = 0x0403_4b50;

/// Entry names in the order the central directory lists them, with their bytes.
#[derive(Debug, Default)]
pub struct Archive {
    pub entries: BTreeMap<String, Vec<u8>>,
    pub order: Vec<String>,
    pub warnings: Vec<Diag>,
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o.checked_add(2)?).map(|s| u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    b.get(o..o.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn corrupt(msg: impl Into<String>) -> Diag {
    Diag::error("TS_BAD_PACKAGE", msg)
}

/// `Err` when a name could escape a directory or is not plain UTF-8 (11 sec 8.1).
pub fn check_name(raw: &[u8]) -> Result<String, String> {
    if raw.len() > MAX_NAME {
        return Err(format!("entry name is {} bytes (limit {MAX_NAME})", raw.len()));
    }
    let name = std::str::from_utf8(raw).map_err(|_| "entry name is not UTF-8".to_string())?;
    if name.is_empty() || name.contains('\0') {
        return Err("empty entry name or a NUL byte in it".into());
    }
    let b = name.as_bytes();
    if b[0] == b'/' || b[0] == b'\\' || (b.len() > 1 && b[1] == b':') {
        return Err(format!("absolute entry name {name:?}"));
    }
    if name.split(['/', '\\']).any(|part| part == "..") {
        return Err(format!("entry name {name:?} contains .."));
    }
    Ok(name.to_string())
}

fn is_archive(name: &str, data: &[u8]) -> bool {
    let lower = name.to_ascii_lowercase();
    [".zip", ".mptiles", ".jar", ".7z", ".gz", ".tar", ".rar"].iter().any(|e| lower.ends_with(e))
        || data.starts_with(b"PK\x03\x04")
        || data.starts_with(b"PK\x05\x06")
        || data.starts_with(&[0x1f, 0x8b])
}

/// Reads every file entry. `Err` for anything 11 sec 8 counts as an `error`.
pub fn read(bytes: &[u8]) -> Result<Archive, Diag> {
    if bytes.len() > MAX_PACKAGE {
        return Err(Diag::error("TS_TOO_LARGE", format!("package is {} bytes (limit {MAX_PACKAGE})", bytes.len())));
    }
    if !bytes.starts_with(b"PK") {
        return Err(Diag::error("TS_NOT_ZIP", "not a ZIP archive"));
    }
    // End of central directory: the last signature within the final 64 KiB + 22 bytes, with the
    // whole 22-byte record inside the file.
    let lo = bytes.len().saturating_sub(22 + 65_535);
    let eocd = (lo..=bytes.len().saturating_sub(22))
        .rev()
        .filter(|&o| o + 22 <= bytes.len())
        .find(|&o| u32_at(bytes, o) == Some(EOCD))
        .ok_or_else(|| Diag::error("TS_NOT_ZIP", "no end of central directory record"))?;
    let eocd_field = |o: usize| u16_at(bytes, eocd + o).ok_or_else(|| corrupt("end of central directory truncated"));
    let eocd_field32 = |o: usize| u32_at(bytes, eocd + o).ok_or_else(|| corrupt("end of central directory truncated"));
    let n = eocd_field(10)? as usize;
    let cd_size = eocd_field32(12)? as usize;
    let cd_off = eocd_field32(16)? as usize;
    if n == 0xFFFF || cd_off == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF {
        return Err(corrupt("ZIP64 archives are not supported"));
    }
    if u16_at(bytes, eocd + 4) != Some(0) || u16_at(bytes, eocd + 6) != Some(0) {
        return Err(corrupt("multi-disk archives are not supported"));
    }
    if n > MAX_ENTRIES {
        return Err(Diag::error("TS_TOO_LARGE", format!("{n} entries (limit {MAX_ENTRIES})")));
    }
    if cd_off.checked_add(cd_size).is_none_or(|e| e > eocd) {
        return Err(corrupt("central directory outside the file"));
    }
    let mut ar = Archive::default();
    let mut total: u64 = 0;
    let mut p = cd_off;
    let mut listed = Vec::new();
    for _ in 0..n {
        if u32_at(bytes, p) != Some(CDIR) {
            return Err(corrupt("bad central directory entry"));
        }
        let field = |o: usize| u16_at(bytes, p + o).ok_or_else(|| corrupt("central directory truncated"));
        let field32 = |o: usize| u32_at(bytes, p + o).ok_or_else(|| corrupt("central directory truncated"));
        let flags = field(8)?;
        let method = field(10)?;
        let crc = field32(16)?;
        let csize = field32(20)? as u64;
        let usize_ = field32(24)? as u64;
        let nlen = field(28)? as usize;
        let elen = field(30)? as usize;
        let clen = field(32)? as usize;
        let local = field32(42)? as usize;
        let raw = bytes.get(p + 46..p + 46 + nlen).ok_or_else(|| corrupt("central directory truncated"))?;
        p += 46 + nlen + elen + clen;
        let name = check_name(raw).map_err(|e| Diag::error("TS_BAD_ENTRY_NAME", e))?;
        if name.ends_with('/') || name.ends_with('\\') {
            continue; // directory
        }
        if flags & 1 != 0 {
            return Err(corrupt(format!("{name}: encrypted entries are not supported")));
        }
        if csize == 0xFFFF_FFFF || usize_ == 0xFFFF_FFFF {
            return Err(corrupt(format!("{name}: ZIP64 entries are not supported")));
        }
        if usize_ > MAX_ENTRY {
            return Err(Diag::error(
                "TS_TOO_LARGE",
                format!("{name}: {usize_} bytes decompressed (limit {MAX_ENTRY})"),
            ));
        }
        if usize_ > csize.max(1) * MAX_RATIO {
            return Err(Diag::error(
                "TS_ZIP_BOMB",
                format!("{name}: compression ratio over {MAX_RATIO}:1 ({csize} → {usize_} bytes)"),
            ));
        }
        total += usize_;
        if total > MAX_TOTAL {
            return Err(Diag::error("TS_TOO_LARGE", format!("more than {MAX_TOTAL} bytes decompressed in total")));
        }
        listed.push((name, method, crc, csize, usize_, local));
    }
    // Second pass: every size and name was checked above, before anything is inflated.
    for (name, method, crc, csize, usize_, local) in listed {
        if u32_at(bytes, local) != Some(LOCAL) {
            return Err(corrupt(format!("{name}: bad local header")));
        }
        let ln = u16_at(bytes, local + 26).ok_or_else(|| corrupt("local header truncated"))? as usize;
        let le = u16_at(bytes, local + 28).ok_or_else(|| corrupt("local header truncated"))? as usize;
        let start = local + 30 + ln + le;
        // Checked: on wasm32 a corrupt `csize` near 2^32 overflows `usize` before `get` can refuse it.
        let data = start
            .checked_add(csize as usize)
            .and_then(|end| bytes.get(start..end))
            .ok_or_else(|| corrupt(format!("{name}: data outside the file")))?;
        let out = match method {
            0 => {
                if csize != usize_ {
                    return Err(corrupt(format!("{name}: stored entry sizes differ")));
                }
                data.to_vec()
            }
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, usize_ as usize)
                .map_err(|_| corrupt(format!("{name}: deflate data is corrupt or larger than declared")))?,
            m => return Err(corrupt(format!("{name}: compression method {m} is not supported"))),
        };
        if out.len() as u64 != usize_ {
            return Err(corrupt(format!("{name}: {} bytes decompressed, {usize_} declared", out.len())));
        }
        if crc32fast::hash(&out) != crc {
            return Err(corrupt(format!("{name}: CRC mismatch")));
        }
        if is_archive(&name, &out) {
            return Err(Diag::error("TS_NESTED_ARCHIVE", format!("{name}: archives inside a tileset are not allowed")));
        }
        if ar.entries.contains_key(&name) {
            ar.warnings.push(Diag::warning("TS_DUPLICATE_ENTRY", format!("{name} appears twice; the first is used")));
            continue;
        }
        ar.order.push(name.clone());
        ar.entries.insert(name, out);
    }
    Ok(ar)
}

/// Writes a ZIP (used by tests and tools; deterministic: fixed date). `deflate` compresses every
/// entry, otherwise they are stored.
pub fn write(entries: &[(&str, &[u8])], deflate: bool) -> Vec<u8> {
    write_level(entries, if deflate { 9 } else { 0 })
}

/// As [`write`], with a deflate level from 1 (fast) to 10; 0 stores.
pub fn write_level(entries: &[(&str, &[u8])], level: u8) -> Vec<u8> {
    let deflate = level > 0;
    let mut out = Vec::new();
    let mut cd = Vec::new();
    for (name, data) in entries {
        let off = out.len() as u32;
        let crc = crc32fast::hash(data);
        let ulen = data.len() as u32;
        let payload = if deflate { miniz_oxide::deflate::compress_to_vec(data, level) } else { data.to_vec() };
        let clen = payload.len() as u32;
        let method: u16 = if deflate { 8 } else { 0 };
        let head = |sig: u32, v: &mut Vec<u8>, central: bool| {
            v.extend_from_slice(&sig.to_le_bytes());
            if central {
                v.extend_from_slice(&20u16.to_le_bytes());
            }
            v.extend_from_slice(&20u16.to_le_bytes()); // version needed
            v.extend_from_slice(&0u16.to_le_bytes()); // flags
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // time
            v.extend_from_slice(&0x21u16.to_le_bytes()); // date 1980-01-01
            v.extend_from_slice(&crc.to_le_bytes());
            v.extend_from_slice(&clen.to_le_bytes());
            v.extend_from_slice(&ulen.to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // extra
        };
        head(LOCAL, &mut out, false);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&payload);
        head(CDIR, &mut cd, true);
        cd.extend_from_slice(&[0; 8]); // comment len, disk, internal attr, external attr (4)
        cd.extend_from_slice(&[0; 2]);
        cd.extend_from_slice(&off.to_le_bytes());
        cd.extend_from_slice(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    let cd_len = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(&EOCD.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_len.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}
