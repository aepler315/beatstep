//! Container and codec decoding with Symphonia (spec 05 sec 2.1).
//!
//! Symphonia is built without its SIMD features, so every target takes the same scalar
//! code paths. MP3 and Vorbis trim encoder delay and padding inside the decoder from the
//! packet trim fields; MP4 gapless data (`iTunSMPB`, else the edit list) is read here
//! because Symphonia's MP4 reader does not report it.

use std::io::Cursor;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Decoded source PCM at its native rate, interleaved f32.
#[derive(Debug, Clone)]
pub struct SourcePcm {
    pub rate: u32,
    pub channels: usize,
    pub data: Vec<f32>,
}

impl SourcePcm {
    pub fn frames(&self) -> usize {
        self.data.len().checked_div(self.channels).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct Decoded {
    pub pcm: SourcePcm,
    pub container: &'static str,
    pub codec: String,
    pub delay_trimmed: u64,
    /// True when the container or decoder signalled gapless information.
    pub gapless_info: bool,
    pub lossy: bool,
    /// A packet failed or the stream ended early; what was valid is kept.
    pub partial: bool,
    /// Decoding stopped at the sample cap (`MAX_DECODED_SAMPLES` for songs).
    pub too_long: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeFailure {
    /// No container or codec Symphonia can read (Opus, HE-AAC, unknown data).
    Unsupported(String),
}

fn container_name(short: &str) -> &'static str {
    match short {
        "wave" | "wav" | "riff" => "wav",
        "flac" => "flac",
        "mp3" | "mpa" | "mp2" | "mp1" => "mp3",
        "ogg" => "ogg",
        "isomp4" | "mp4" => "mp4",
        "aiff" => "aiff",
        "caf" => "caf",
        _ => "other",
    }
}

/// Cap on decoded samples, all channels together (2^29 f32 = 2 GiB), so a long or hostile
/// file cannot exhaust memory. Hitting it reports `ING_TOO_LONG`.
pub const MAX_DECODED_SAMPLES: u64 = 1 << 29;

pub fn decode(bytes: &[u8], ext_hint: Option<&str>) -> Result<Decoded, DecodeFailure> {
    decode_capped(bytes, ext_hint, MAX_DECODED_SAMPLES)
}

/// `decode` with a caller's cap on decoded samples (all channels together). Decoding stops
/// with `too_long` before a packet would take the PCM past `max_samples`, so at most
/// `max_samples` samples are ever held. Tileset sounds use a much smaller cap than songs.
pub fn decode_capped(bytes: &[u8], ext_hint: Option<&str>, max_samples: u64) -> Result<Decoded, DecodeFailure> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = ext_hint {
        hint.with_extension(e);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| DecodeFailure::Unsupported(e.to_string()))?;
    let container = container_name(format.format_info().short_name);
    let track =
        format.default_track(TrackType::Audio).ok_or_else(|| DecodeFailure::Unsupported("no audio track".into()))?;
    let mut track_id = track.id;
    let mut expected_frames = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| DecodeFailure::Unsupported("no audio codec parameters".into()))?
        .clone();
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .map_err(|e| DecodeFailure::Unsupported(e.to_string()))?;
    let codec = decoder.codec_info().short_name.to_string();
    let lossy = matches!(codec.as_str(), "mp3" | "mp2" | "mp1" | "aac" | "vorbis");

    let mut rate = params.sample_rate.unwrap_or(0);
    let mut channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(0);
    let mut data: Vec<f32> = Vec::new();
    let mut planar: Vec<Vec<f32>> = Vec::new();
    let mut partial = false;
    let mut trimmed: u64 = 0;
    let mut gapless = false;
    let mut too_long = false;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            // A chained Ogg file starts its next stream here. Carry on with that stream's audio
            // track when its rate and channels match; otherwise keep what we have, marked
            // partial (SPEC-NOTES 24i).
            Err(Error::ResetRequired) => {
                let next = format.default_track(TrackType::Audio).and_then(|t| {
                    let p = t.codec_params.as_ref()?.audio()?.clone();
                    Some((t.id, t.num_frames, p))
                });
                let Some((id, n, p)) = next else {
                    partial = true;
                    break;
                };
                let same = p.sample_rate.is_none_or(|r| rate == 0 || r == rate)
                    && p.channels.as_ref().is_none_or(|c| channels == 0 || c.count() == channels);
                match (same, symphonia::default::get_codecs().make_audio_decoder(&p, &AudioDecoderOptions::default())) {
                    (true, Ok(d)) => {
                        decoder = d;
                        track_id = id;
                        // The stated length now covers every stream so far.
                        let got = (data.len() / channels.max(1)) as u64;
                        expected_frames = n.map(|n| got + n);
                        continue;
                    }
                    _ => {
                        partial = true;
                        break;
                    }
                }
            }
            Err(_) => {
                partial = true;
                break;
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        if packet.trim_start.get() > 0 || packet.trim_end.get() > 0 {
            gapless = true;
            trimmed += packet.trim_start.get();
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                let spec = buf.spec();
                let ch = spec.channels().count();
                if rate == 0 {
                    rate = spec.rate();
                }
                if channels == 0 {
                    channels = ch;
                }
                if ch != channels || spec.rate() != rate {
                    // A mid-stream format change: keep what we have.
                    partial = true;
                    break;
                }
                buf.copy_to_vecs_planar::<f32>(&mut planar);
                let frames = buf.frames();
                if (data.len() + frames * ch) as u64 > max_samples {
                    too_long = true;
                    break;
                }
                data.reserve(frames * ch);
                for f in 0..frames {
                    for plane in planar.iter().take(ch) {
                        data.push(plane[f]);
                    }
                }
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => {
                partial = true;
                continue;
            }
            Err(_) => {
                partial = true;
                break;
            }
        }
    }
    if rate == 0 || channels == 0 {
        return Err(DecodeFailure::Unsupported("stream has no sample rate or channels".into()));
    }
    // A stream that ends cleanly but well short of the length its header promised was cut
    // off (spec 15 ING-07). MP3 lengths count only when an Xing, Info or VBRI tag gave them;
    // otherwise Symphonia estimates them from the bitrate.
    let length_trusted = container != "mp3" || mp3_has_length_tag(bytes);
    if let (Some(n), true) = (expected_frames, length_trusted && !too_long) {
        let got = (data.len() / channels) as u64;
        if got + SHORT_TOLERANCE < n {
            partial = true;
        }
    }

    let mut pcm = SourcePcm { rate, channels, data };
    if container == "mp4" {
        if let Some((delay, total)) = mp4_gapless(bytes, track_id, rate) {
            gapless = true;
            trimmed = trimmed.saturating_add(apply_gapless(&mut pcm, delay, total));
        }
    }
    Ok(Decoded { pcm, container, codec, delay_trimmed: trimmed, gapless_info: gapless, lossy, partial, too_long })
}

/// Drops `delay` priming frames and keeps at most `total` after them; returns the frames
/// dropped. Both are clamped to the frame count while still `u64`, so a bogus length such as
/// 2^32 means the same on wasm32 as on 64-bit targets (SPEC-NOTES 24k).
pub fn apply_gapless(pcm: &mut SourcePcm, delay: u64, total: Option<u64>) -> u64 {
    let ch = pcm.channels.max(1);
    let frames = pcm.frames() as u64;
    let d = delay.min(frames);
    pcm.data.drain(..d as usize * ch);
    if let Some(t) = total {
        let keep = t.min(pcm.frames() as u64);
        pcm.data.truncate(keep as usize * ch);
    }
    d
}

/// Frames a stream may fall short of its stated length before it counts as truncated
/// (two MP3 granule pairs, which covers decoder flush differences).
const SHORT_TOLERANCE: u64 = 2304;

/// True when the first MPEG frame after any ID3v2 tag carries an Xing, Info or VBRI tag.
fn mp3_has_length_tag(b: &[u8]) -> bool {
    let mut at = 0usize;
    if b.len() >= 10 && &b[..3] == b"ID3" {
        let size = b[6..10].iter().fold(0usize, |a, &x| (a << 7) | usize::from(x & 0x7f));
        at = 10 + size + if b[5] & 0x10 != 0 { 10 } else { 0 };
    }
    let window = b.get(at..b.len().min(at + 4096)).unwrap_or(&[]);
    window.windows(4).any(|w| w == b"Xing" || w == b"Info" || w == b"VBRI")
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn be64(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8).map(|s| u64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// Iterate the boxes in `b`, returning `(type, payload)` pairs.
fn boxes(b: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 8 <= b.len() {
        let size32 = be32(b, at).unwrap_or(0) as u64;
        let ty = [b[at + 4], b[at + 5], b[at + 6], b[at + 7]];
        let (hdr, size) = match size32 {
            0 => (8u64, (b.len() - at) as u64),
            1 => match be64(b, at + 8) {
                Some(s) => (16, s),
                None => break,
            },
            s => (8, s),
        };
        // `at + 8 <= b.len()`, so the subtraction is safe; never form `at + size`, which a
        // damaged 64-bit size near u64::MAX would overflow.
        if size < hdr || size > (b.len() - at) as u64 {
            break;
        }
        out.push((ty, &b[at + hdr as usize..at + size as usize]));
        at += size as usize;
    }
    out
}

fn find_path<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (first, rest) = path.split_first()?;
    for (ty, payload) in boxes(b) {
        if &ty == *first {
            if rest.is_empty() {
                return Some(payload);
            }
            // `meta` is a full box: 4 bytes of version and flags before its children.
            let inner = if &ty == b"meta" { payload.get(4..)? } else { payload };
            if let Some(r) = find_path(inner, rest) {
                return Some(r);
            }
        }
    }
    None
}

/// `(encoder delay, original length)` in frames at `rate` (the decoded sample rate), from
/// `iTunSMPB`, else from the edit list of the `trak` whose `tkhd` track id is `track_id` (the
/// audio track being decoded). Edit-list times are in the track's media timescale, which need
/// not be the sample rate, so they are converted to frames (SPEC-NOTES 24n).
pub fn mp4_gapless(bytes: &[u8], track_id: u32, rate: u32) -> Option<(u64, Option<u64>)> {
    if let Some(v) = itunsmpb(bytes) {
        return Some(v);
    }
    // moov/trak/edts/elst: take the first edit with media_time >= 0 (empty edits are -1).
    // Its segment_duration (movie timescale) gives the length to keep.
    let moov = find_path(bytes, &[b"moov"])?;
    let movie_ts = find_path(moov, &[b"mvhd"]).and_then(timescale)?;
    for (ty, trak) in boxes(moov) {
        if &ty != b"trak" || find_path(trak, &[b"tkhd"]).and_then(tkhd_track_id) != Some(track_id) {
            continue;
        }
        let Some(elst) = find_path(trak, &[b"edts", b"elst"]) else { continue };
        let media_ts = find_path(trak, &[b"mdia", b"mdhd"]).and_then(timescale)?;
        let version = *elst.first()?;
        let count = be32(elst, 4)? as usize;
        let mut at = 8usize;
        for _ in 0..count.min(64) {
            let (seg, media_time): (u64, i64) = if version == 1 {
                let v = (be64(elst, at)?, be64(elst, at + 8)? as i64);
                at += 20;
                v
            } else {
                let v = (be32(elst, at)? as u64, be32(elst, at + 4)? as i32 as i64);
                at += 12;
                v
            };
            if media_time >= 0 {
                if media_time == 0 {
                    return None;
                }
                // movie timescale -> media timescale -> frames at the decoded rate
                let to_frames = |v: u128| u64::try_from(v * rate as u128 / media_ts.max(1) as u128).unwrap_or(u64::MAX);
                let total = to_frames(seg as u128 * media_ts as u128 / movie_ts.max(1) as u128);
                return Some((to_frames(media_time as u128), if total > 0 { Some(total) } else { None }));
            }
        }
    }
    None
}

/// Track id of a `tkhd` full box payload (after version, flags and the two timestamps).
fn tkhd_track_id(b: &[u8]) -> Option<u32> {
    match *b.first()? {
        1 => be32(b, 20),
        _ => be32(b, 12),
    }
}

/// Timescale field of an `mvhd` or `mdhd` full box payload.
fn timescale(b: &[u8]) -> Option<u32> {
    match *b.first()? {
        1 => be32(b, 20),
        _ => be32(b, 12),
    }
}

fn itunsmpb(bytes: &[u8]) -> Option<(u64, Option<u64>)> {
    let ilst = find_path(bytes, &[b"moov", b"udta", b"meta", b"ilst"])?;
    for (ty, item) in boxes(ilst) {
        if &ty != b"----" {
            continue;
        }
        let parts = boxes(item);
        let named = parts.iter().any(|(t, p)| t == b"name" && p.get(4..) == Some(b"iTunSMPB".as_slice()));
        if !named {
            continue;
        }
        let data = parts.iter().find(|(t, _)| t == b"data")?.1;
        let text = std::str::from_utf8(data.get(8..)?).ok()?;
        let f: Vec<u64> = text.split_whitespace().filter_map(|w| u64::from_str_radix(w, 16).ok()).collect();
        // fields: 0, delay, padding, original length (hex)
        if f.len() >= 4 {
            return Some((f[1], if f[3] > 0 { Some(f[3]) } else { None }));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(ty: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((8 + payload.len()) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(ty);
        v.extend_from_slice(payload);
        v
    }

    /// Version-0 full box payload with `field` at byte 12 (timescale or track id), padded.
    fn full_v0(field: u32) -> Vec<u8> {
        let mut v = vec![0u8; 12];
        v.extend_from_slice(&field.to_be_bytes());
        v.extend_from_slice(&[0u8; 8]);
        v
    }

    fn trak(id: u32, media_ts: u32, seg: u32, media_time: i32) -> Vec<u8> {
        let mut elst = vec![0u8; 4];
        elst.extend_from_slice(&1u32.to_be_bytes());
        elst.extend_from_slice(&seg.to_be_bytes());
        elst.extend_from_slice(&media_time.to_be_bytes());
        elst.extend_from_slice(&[0, 1, 0, 0]);
        let mut body = bx(b"tkhd", &full_v0(id));
        body.extend(bx(b"mdia", &bx(b"mdhd", &full_v0(media_ts))));
        body.extend(bx(b"edts", &bx(b"elst", &elst)));
        bx(b"trak", &body)
    }

    fn movie(traks: &[Vec<u8>]) -> Vec<u8> {
        let mut body = bx(b"mvhd", &full_v0(1000));
        for t in traks {
            body.extend_from_slice(t);
        }
        bx(b"moov", &body)
    }

    #[test]
    fn gapless_edit_list_comes_from_the_audio_track() {
        // Video (id 1, 90 kHz) before audio (id 2, 44.1 kHz); one second of movie time.
        let audio = trak(2, 44_100, 1000, 2112);
        let m = movie(&[trak(1, 90_000, 1000, 0), audio.clone()]);
        assert_eq!(mp4_gapless(&m, 2, 44_100), Some((2112, Some(44_100))));
        let m = movie(&[trak(1, 90_000, 1000, 3000), audio]);
        assert_eq!(mp4_gapless(&m, 2, 44_100), Some((2112, Some(44_100))));
        assert_eq!(mp4_gapless(&m, 7, 44_100), None, "no such track");
    }

    #[test]
    fn gapless_edit_list_times_are_converted_to_frames() {
        // 48 kHz audio in a 1 kHz media timescale: 50 ticks of priming are 2 400 frames, and one
        // second of movie time is 48 000 frames, not 50 and 1 000.
        let m = movie(&[trak(1, 1000, 1000, 50)]);
        assert_eq!(mp4_gapless(&m, 1, 48_000), Some((2400, Some(48_000))));
        // a media timescale twice the sample rate halves both
        let m = movie(&[trak(1, 88_200, 1000, 4224)]);
        assert_eq!(mp4_gapless(&m, 1, 44_100), Some((2112, Some(44_100))));
    }

    #[test]
    fn gapless_lengths_past_u32_are_clamped_before_narrowing() {
        let pcm = |n: usize| SourcePcm { rate: 44100, channels: 2, data: (0..2 * n).map(|i| i as f32).collect() };
        // a delay of 2^32 used to become 0 on wasm32 and drain everything on 64-bit targets
        let mut p = pcm(100);
        assert_eq!(apply_gapless(&mut p, 1 << 32, None), 100);
        assert!(p.data.is_empty());
        let mut p = pcm(100);
        assert_eq!(apply_gapless(&mut p, 10, Some((1 << 32) + 5)), 10);
        assert_eq!(p.frames(), 90);
        let mut p = pcm(100);
        assert_eq!(apply_gapless(&mut p, 10, Some(50)), 10);
        assert_eq!((p.frames(), p.data[0]), (50, 20.0));
    }

    #[test]
    fn huge_extended_box_size_does_not_overflow() {
        // An 8-byte `free` box, then an extended-size box claiming u64::MAX bytes.
        let mut b = bx(b"free", &[]);
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(b"junk");
        b.extend_from_slice(&u64::MAX.to_be_bytes());
        assert_eq!(boxes(&b).len(), 1);
        assert_eq!(mp4_gapless(&b, 1, 44_100), None);
    }
}
