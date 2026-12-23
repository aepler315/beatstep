#!/usr/bin/env python3
"""Independent numpy reference for the neural tier (spec 05 sec 7, BEAT-12 stand-in).

A float64 transliteration of the official Beat This code (CPJKU/beat_this, MIT): the
torchaudio log-mel front end, the model (stem, partial frequency/time transformers, RoFormer,
SumHead) and split_predict_aggregate (chunks of 1500 frames, border 6, keep_first). It was
written from the official Python sources, not from our Rust port, so agreement between the
two is evidence that the port is right.

It reads our `.mpnn` weights file, the canonical PCM (raw little-endian f32, 22 050 Hz mono)
and the JSON that `mpe-cli nn-activations` wrote, and compares the log-mel spectrogram and
the beat and downbeat logits within tolerance.

    python3 -I tools/nn/reference.py weights.mpnn pcm.f32 activations.json

Needs numpy only. PyTorch is not used, so this checks the port against the published
algorithm; parity with the official PyTorch model on the released weights (BEAT-12 proper)
still needs torch and the checkpoint.
"""

import json
import math
import struct
import sys

import numpy as np

SR, N_FFT, HOP, N_MELS, F_MIN, F_MAX = 22050, 1024, 441, 128, 30.0, 11000.0
CHUNK, BORDER = 1500, 6


def read_mpnn(path):
    b = open(path, "rb").read()
    if b[:4] != b"MPNN" or struct.unpack("<I", b[4:8])[0] != 1:
        raise SystemExit(f"{path}: not an MPNN v1 file")
    hl = struct.unpack("<I", b[8:12])[0]
    head = json.loads(b[12:12 + hl])
    start = (12 + hl + 3) // 4 * 4
    data = np.frombuffer(b[start:], dtype="<f4")
    w = {}
    for t in head["tensors"]:
        n = int(np.prod(t["shape"])) if t["shape"] else 1
        w[t["name"]] = data[t["offset"]:t["offset"] + n].astype(np.float64).reshape(t["shape"])
    return head, w


# ---- front end: torchaudio.transforms.MelSpectrogram + log1p(1000 x) ----

def hz_to_mel(f):
    f = np.asarray(f, dtype=np.float64)
    f_sp, min_log_hz, min_log_mel, logstep = 200.0 / 3, 1000.0, 15.0, math.log(6.4) / 27.0
    return np.where(f >= min_log_hz, min_log_mel + np.log(np.maximum(f, 1e-10) / min_log_hz) / logstep, f / f_sp)


def mel_to_hz(m):
    m = np.asarray(m, dtype=np.float64)
    f_sp, min_log_hz, min_log_mel, logstep = 200.0 / 3, 1000.0, 15.0, math.log(6.4) / 27.0
    return np.where(m >= min_log_mel, min_log_hz * np.exp(logstep * (m - min_log_mel)), f_sp * m)


def filterbank():
    """torchaudio.functional.melscale_fbanks(513, 30, 11000, 128, 22050, norm=None, 'slaney')."""
    all_freqs = np.linspace(0, SR // 2, N_FFT // 2 + 1)
    m_pts = np.linspace(hz_to_mel(F_MIN), hz_to_mel(F_MAX), N_MELS + 2)
    f_pts = mel_to_hz(m_pts)
    f_diff = f_pts[1:] - f_pts[:-1]
    slopes = f_pts[None, :] - all_freqs[:, None]
    down = -slopes[:, :-2] / f_diff[:-1]
    up = slopes[:, 2:] / f_diff[1:]
    return np.maximum(0.0, np.minimum(down, up))  # (513, 128)


def log_mel(pcm):
    x = np.pad(pcm.astype(np.float64), (N_FFT // 2, N_FFT // 2), mode="reflect")
    t = 1 + (len(x) - N_FFT) // HOP
    win = 0.5 - 0.5 * np.cos(2 * np.pi * np.arange(N_FFT) / N_FFT)  # periodic Hann
    idx = np.arange(N_FFT)[None, :] + HOP * np.arange(t)[:, None]
    spec = np.abs(np.fft.rfft(x[idx] * win, axis=1)) / math.sqrt(N_FFT)  # normalized="frame_length"
    return np.log1p(1000.0 * (spec @ filterbank()))  # (t, 128)


# ---- model ----

_erf = np.frompyfunc(math.erf, 1, 1)


def gelu(x):
    return 0.5 * x * (1.0 + _erf(x / math.sqrt(2.0)).astype(np.float64))


def rmsnorm(x, gamma):
    n = np.sqrt((x * x).sum(-1, keepdims=True))
    return x / np.maximum(n, 1e-12) * math.sqrt(x.shape[-1]) * gamma


def linear(x, w, p, bias=True):
    y = x @ w[p + ".weight"].T
    return y + w[p + ".bias"] if bias else y


def batchnorm(x, w, p, axis):
    shape = [1] * x.ndim
    shape[axis] = -1
    g = w[p + ".weight"] / np.sqrt(w[p + ".running_var"] + 1e-5)
    return (x - w[p + ".running_mean"].reshape(shape)) * g.reshape(shape) + w[p + ".bias"].reshape(shape)


class Rotary:
    def __init__(self, w, head_dim):
        stored = [v for k, v in w.items() if k.endswith("rotary_embed.freqs")]
        if stored:
            self.freqs = stored[0]
        else:
            self.freqs = 1.0 / (10000.0 ** (np.arange(0, head_dim, 2)[: head_dim // 2] / head_dim))

    def rotate(self, t):
        """rotary_embedding_torch.rotate_queries_or_keys on (..., n, d), positions 0..n-1."""
        n = t.shape[-2]
        ang = np.repeat(np.arange(n, dtype=np.float64)[:, None] * self.freqs[None, :], 2, axis=-1)
        pairs = t.reshape(t.shape[:-1] + (-1, 2))
        rot = np.stack([-pairs[..., 1], pairs[..., 0]], axis=-1).reshape(t.shape)
        return t * np.cos(ang) + rot * np.sin(ang)


def attention(x, w, p, head_dim, rope):
    """roformer.Attention on (batch, n, dim)."""
    x = rmsnorm(x, w[p + ".norm.gamma"])
    b, n, _ = x.shape
    qkv = linear(x, w, p + ".to_qkv", bias=False)
    h = qkv.shape[-1] // (3 * head_dim)
    qkv = qkv.reshape(b, n, 3, h, head_dim).transpose(2, 0, 3, 1, 4)  # "b n (qkv h d) -> qkv b h n d"
    q, k, v = rope.rotate(qkv[0]), rope.rotate(qkv[1]), qkv[2]
    out = np.empty_like(q)
    for i in range(b):  # one sequence at a time keeps the score matrix small
        s = q[i] @ k[i].transpose(0, 2, 1) / math.sqrt(head_dim)
        s = np.exp(s - s.max(-1, keepdims=True))
        out[i] = (s / s.sum(-1, keepdims=True)) @ v[i]
    gates = 1.0 / (1.0 + np.exp(-linear(x, w, p + ".to_gates")))  # (b, n, h)
    out = out * gates.transpose(0, 2, 1)[..., None]
    out = out.transpose(0, 2, 1, 3).reshape(b, n, h * head_dim)
    return linear(out, w, p + ".to_out.0", bias=False)


def feedforward(x, w, p):
    x = rmsnorm(x, w[p + ".net.0.gamma"])
    return linear(gelu(linear(x, w, p + ".net.1")), w, p + ".net.4")


def conv2d(x, weight, stride_f):
    """Conv2d on (c, f, t), kernel (kf, 3), stride (stride_f, 1), padding (0, 1), no bias."""
    o, c, kf, kt = weight.shape
    xp = np.pad(x, ((0, 0), (0, 0), (1, 1)))
    fo = (x.shape[1] - kf) // stride_f + 1
    t = x.shape[2]
    out = np.zeros((o, fo, t))
    for a in range(kf):
        for b in range(kt):
            patch = xp[:, a:a + stride_f * (fo - 1) + 1:stride_f, b:b + t]
            out += np.einsum("oc,cft->oft", weight[:, :, a, b], patch)
    return out


def forward(spect, w, hp):
    """BeatThis.forward on one chunk (t, 128); returns (beat, downbeat) logits."""
    head_dim = hp["head_dim"]
    rope = Rotary(w, head_dim)
    x = spect.T  # (f, t)
    x = batchnorm(x, w, "frontend.stem.bn1d", 0)[None]  # (1, f, t)
    x = conv2d(x, w["frontend.stem.conv2d.weight"], 4)
    x = gelu(batchnorm(x, w, "frontend.stem.bn2d", 0))  # (c, f, t)
    for i in range(3):
        p = f"frontend.blocks.{i}"
        c, f, t = x.shape
        y = x.transpose(2, 1, 0)  # (t, f, c): "b c f t -> (b t) f c"
        y = y + attention(y, w, p + ".partial.attnF", head_dim, rope)
        y = y + feedforward(y, w, p + ".partial.ffF")
        y = y.transpose(1, 0, 2)  # (f, t, c)
        y = y + attention(y, w, p + ".partial.attnT", head_dim, rope)
        y = y + feedforward(y, w, p + ".partial.ffT")
        x = y.transpose(2, 0, 1)  # (c, f, t)
        x = conv2d(x, w[p + ".conv2d.weight"], 2)
        x = gelu(batchnorm(x, w, p + ".norm", 0))
    c, f, t = x.shape
    x = x.transpose(2, 0, 1).reshape(1, t, c * f)  # "b c f t -> b t (c f)"
    x = linear(x, w, "frontend.linear")
    layer = 0
    while f"transformer_blocks.layers.{layer}.0.norm.gamma" in w:
        p = f"transformer_blocks.layers.{layer}"
        x = attention(x, w, p + ".0", head_dim, rope) + x
        x = feedforward(x, w, p + ".1") + x
        layer += 1
    x = rmsnorm(x, w["transformer_blocks.norm.gamma"])
    bd = linear(x, w, "task_heads.beat_downbeat_lin")[0]
    beat, down = bd[:, 0], bd[:, 1]
    if hp.get("sum_head", True):
        beat = beat + down
    return beat, down


def split_predict_aggregate(spect, w, hp):
    n = len(spect)
    starts = list(np.arange(-BORDER, n - BORDER, CHUNK - 2 * BORDER))
    if n > CHUNK - 2 * BORDER:
        starts[-1] = n - (CHUNK - BORDER)
    beat = np.full(n, -1000.0)
    down = np.full(n, -1000.0)
    preds = []
    for s in starts:
        ch = spect[max(s, 0):min(s + CHUNK, n)]
        ch = np.pad(ch, ((max(0, -s), max(0, min(BORDER, s + CHUNK - n))), (0, 0)))
        b, d = forward(ch, w, hp)
        preds.append((s, b[BORDER:-BORDER], d[BORDER:-BORDER]))
    for s, b, d in reversed(preds):  # keep_first
        lo, hi = s + BORDER, min(s + CHUNK - BORDER, n)
        beat[lo:hi] = b[: hi - lo]
        down[lo:hi] = d[: hi - lo]
    return beat, down


def infer_hparams(head, w):
    hp = dict(head.get("hparams") or {})
    if "head_dim" not in hp:
        g = w["frontend.blocks.0.partial.attnF.to_gates.weight"]
        hp["head_dim"] = w["frontend.stem.conv2d.weight"].shape[0] // g.shape[0]
    return hp


def main():
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    head, w = read_mpnn(sys.argv[1])
    hp = infer_hparams(head, w)
    pcm = np.fromfile(sys.argv[2], dtype="<f4")
    got = json.load(open(sys.argv[3]))
    n_mel_frames = got["frames"]

    mel = log_mel(pcm)
    fails = []
    mel_got = np.asarray(got["mel"], dtype=np.float64).reshape(n_mel_frames, N_MELS)
    if mel.shape != mel_got.shape:
        raise SystemExit(f"mel shape: reference {mel.shape}, port {mel_got.shape}")
    # NaN or infinity (the port writes them as JSON null) would make every difference NaN, and
    # NaN > limit is false, so non-finite values fail outright (SPEC-NOTES 100f).
    if not (np.isfinite(mel).all() and np.isfinite(mel_got).all()):
        print("log-mel: non-finite values")
        fails.append("log-mel")
    else:
        mel_err = np.abs(mel - mel_got).max()
        print(f"log-mel: {mel.shape[0]} frames, max abs difference {mel_err:.2e}")
        if mel_err > 2e-4:
            fails.append("log-mel")

    # The model runs on the port's own spectrogram so that the two checks are independent.
    beat, down = split_predict_aggregate(mel_got, w, hp)
    for name, ref, port in (("beat", beat, got["beat"]), ("downbeat", down, got["downbeat"])):
        port = np.asarray(port, dtype=np.float64)
        if ref.shape != port.shape or not (np.isfinite(ref).all() and np.isfinite(port).all()):
            print(f"{name}: non-finite values or a shape mismatch")
            fails.append(name)
            continue
        scale = max(1.0, np.abs(ref).max())
        err = np.abs(ref - port).max()
        agree = np.mean((ref >= 0) == (port >= 0))
        print(f"{name}: max abs difference {err:.2e} (logit range ±{scale:.1f}), sign agreement {agree:.4%}")
        if err > 2e-3 * scale:
            fails.append(name)
    if fails:
        raise SystemExit("parity FAIL: " + ", ".join(fails))
    print("parity ok")


if __name__ == "__main__":
    main()
