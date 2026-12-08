//! Minimal gzip (RFC 1952) over `miniz_oxide`: one member, no optional header fields, mtime 0,
//! so the same JSON always gives the same bytes.

/// Compress `data` into a gzip member.
pub fn compress(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend(crc32fast::hash(data).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

/// Decompress one gzip member, refusing more than `limit` bytes of output.
pub fn decompress(b: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    if b.len() < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        return Err("not a gzip file".into());
    }
    let flg = b[3];
    let mut at = 10usize;
    if flg & 4 != 0 {
        let xlen = u16::from_le_bytes([*b.get(at).ok_or("truncated")?, *b.get(at + 1).ok_or("truncated")?]) as usize;
        at += 2 + xlen;
    }
    for bit in [8u8, 16] {
        if flg & bit != 0 {
            while *b.get(at).ok_or("truncated")? != 0 {
                at += 1;
            }
            at += 1;
        }
    }
    if flg & 2 != 0 {
        at += 2;
    }
    if at + 8 > b.len() {
        return Err("truncated".into());
    }
    let body = &b[at..b.len() - 8];
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, limit).map_err(|e| format!("{e:?}"))?;
    let crc = u32::from_le_bytes(b[b.len() - 8..b.len() - 4].try_into().unwrap());
    let len = u32::from_le_bytes(b[b.len() - 4..].try_into().unwrap());
    if crc32fast::hash(&out) != crc || out.len() as u32 != len {
        return Err("checksum mismatch".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trip() {
        let d = b"{\"a\":1,\"b\":[1,2,3]}".repeat(50);
        let z = super::compress(&d);
        assert_eq!(super::decompress(&z, 1 << 20).unwrap(), d);
        assert!(super::decompress(&z[..z.len() - 1], 1 << 20).is_err());
        assert!(super::decompress(&z, 10).is_err());
    }
}
