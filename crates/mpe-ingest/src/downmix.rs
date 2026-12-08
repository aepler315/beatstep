//! Downmix to mono (spec 05 sec 2.2): `mono[n] = (Σ_c x_c[n]) / C`, channels summed in index
//! order in f32.

pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    let c = channels as f32;
    interleaved
        .chunks_exact(channels)
        .map(|fr| {
            let mut s = 0.0f32;
            for &v in fr {
                s += v;
            }
            s / c
        })
        .collect()
}
