//! PNG decoding with the caps of 11 sec 8.1. Images are RGBA8, row-major from the top.

use mpe_core::Diag;

pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u64 = 64_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Reads only the header: `(width, height)`.
pub fn dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_limits(png::Limits { bytes: 256 << 20 });
    let r = dec.read_info().map_err(|e| format!("not a readable PNG: {e}"))?;
    let i = r.info();
    Ok((i.width, i.height))
}

/// Decodes a PNG to RGBA8. `budget` is the number of pixels still allowed across all images;
/// it is reduced by this image's pixels. Size caps are errors (`TS_TOO_LARGE`); anything
/// unreadable is `Err` with a message for the caller to turn into a warning.
pub fn decode(bytes: &[u8], budget: &mut u64) -> Result<Result<Image, String>, Diag> {
    let (w, h) = match dimensions(bytes) {
        Ok(d) => d,
        Err(e) => return Ok(Err(e)),
    };
    if w > MAX_SIDE || h > MAX_SIDE {
        return Err(Diag::error("TS_TOO_LARGE", format!("{w}×{h} px image (limit {MAX_SIDE} px a side)")));
    }
    let px = w as u64 * h as u64;
    if px > *budget {
        return Err(Diag::error("TS_TOO_LARGE", format!("images exceed {MAX_PIXELS} pixels in total")));
    }
    *budget -= px;
    let mut dec = png::Decoder::new(bytes);
    dec.set_limits(png::Limits { bytes: (px as usize) * 8 + (1 << 20) });
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = match dec.read_info() {
        Ok(r) => r,
        Err(e) => return Ok(Err(format!("not a readable PNG: {e}"))),
    };
    let mut buf = vec![0; r.output_buffer_size()];
    let info = match r.next_frame(&mut buf) {
        Ok(i) => i,
        Err(e) => return Ok(Err(format!("PNG data is damaged: {e}"))),
    };
    buf.truncate(info.buffer_size());
    let n = px as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return Ok(Err("indexed PNG was not expanded".into())),
    };
    if rgba.len() != n * 4 {
        return Ok(Err("PNG decoded to the wrong size".into()));
    }
    Ok(Ok(Image { width: w, height: h, rgba }))
}

/// Encodes RGBA8 as PNG (tools and tests).
pub fn encode(img: &Image) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, img.width, img.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("png header");
        w.write_image_data(&img.rgba).expect("png data");
    }
    out
}
