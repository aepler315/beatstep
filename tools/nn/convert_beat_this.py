#!/usr/bin/env python3
"""Convert an official Beat This checkpoint (.ckpt) to our weights file (.mpnn), numpy only.

    python3 -I tools/nn/convert_beat_this.py small0.ckpt small0.mpnn [--pin]
    python3 -I tools/nn/convert_beat_this.py --self-test some.mpnn

The checkpoint is a PyTorch zip (data.pkl plus raw tensor storages). It is read with a
restricted unpickler that knows only the handful of names a tensor checkpoint needs; any
other class in the pickle becomes an inert placeholder, so loading runs no code from the
file. Keys lose the Lightning "model." prefix and torch.compile's "_orig_mod."; BatchNorm's
num_batches_tracked counters and anything outside the model are dropped. The checkpoint's
hyper_parameters that are plain JSON values are copied into the header's "hparams".

It prints the file's SHA-256. With --pin it also writes that hash into
crates/mpe-beat/src/nn/weights.rs (PINNED_SHA256), so the build trusts this file only.

--self-test writes a checkpoint in PyTorch's layout from an existing .mpnn (without torch),
converts it back and checks that every tensor round-trips.
"""

import collections
import hashlib
import io
import json
import pickle
import re
import struct
import sys
import zipfile
from pathlib import Path

import numpy as np

DTYPES = {
    "FloatStorage": np.float32, "DoubleStorage": np.float64, "HalfStorage": np.float16,
    "BFloat16Storage": "bfloat16", "LongStorage": np.int64, "IntStorage": np.int32,
    "ShortStorage": np.int16, "CharStorage": np.int8, "ByteStorage": np.uint8, "BoolStorage": np.bool_,
}


class _Inert:
    """Stands in for any class the unpickler does not know; holds its state and does nothing."""

    def __init__(self, *a, **k):
        self.args = a

    def __setstate__(self, state):
        self.state = state


class _StorageType:
    def __init__(self, name):
        self.name = name


def _rebuild_tensor_v2(storage, offset, size, stride, *rest):
    arr, = storage
    size, stride = tuple(size), tuple(stride)
    if not size:
        return arr[offset].copy()
    item = arr.itemsize
    view = np.lib.stride_tricks.as_strided(arr[offset:], shape=size, strides=tuple(s * item for s in stride))
    return np.array(view)


def _rebuild_parameter(data, *rest):
    return data


class _Unpickler(pickle.Unpickler):
    def __init__(self, f, read_storage):
        super().__init__(f)
        self.read_storage = read_storage

    def find_class(self, module, name):
        if module == "collections" and name == "OrderedDict":
            return collections.OrderedDict
        if module == "torch._utils" and name == "_rebuild_tensor_v2":
            return _rebuild_tensor_v2
        if module == "torch._utils" and name == "_rebuild_parameter":
            return _rebuild_parameter
        if module == "torch" and name in DTYPES:
            return _StorageType(name)
        return _Inert

    def persistent_load(self, pid):
        # ('storage', storage_type, key, location, numel)
        if not (isinstance(pid, tuple) and pid and pid[0] == "storage"):
            raise pickle.UnpicklingError("unexpected persistent id")
        st, key = pid[1], str(pid[2])
        name = st.name if isinstance(st, _StorageType) else "FloatStorage"
        return (self.read_storage(key, DTYPES.get(name, np.float32)),)


def read_checkpoint(path):
    z = zipfile.ZipFile(path)
    pkl = [n for n in z.namelist() if n.endswith("/data.pkl") or n == "data.pkl"]
    if len(pkl) != 1:
        raise SystemExit(f"{path}: not a PyTorch zip checkpoint")
    root = pkl[0][: -len("data.pkl")]

    def read_storage(key, dtype):
        raw = z.read(f"{root}data/{key}")
        if dtype == "bfloat16":
            u = np.frombuffer(raw, dtype="<u2").astype(np.uint32) << 16
            return u.view(np.float32)
        return np.frombuffer(raw, dtype=np.dtype(dtype).newbyteorder("<"))

    return _Unpickler(io.BytesIO(z.read(pkl[0])), read_storage).load()


def model_tensors(ckpt):
    sd = ckpt.get("state_dict", ckpt) if isinstance(ckpt, dict) else None
    if not isinstance(sd, dict):
        raise SystemExit("the checkpoint has no state_dict")
    out = {}
    for k, v in sd.items():
        if not isinstance(v, np.ndarray):
            continue
        k = k.replace("_orig_mod.", "")
        if k.startswith("model."):
            k = k[len("model."):]
        if not k.startswith(("frontend.", "transformer_blocks.", "task_heads.")):
            continue
        if k.endswith("num_batches_tracked"):
            continue
        out[k] = v.astype(np.float32)
    if "frontend.stem.conv2d.weight" not in out:
        raise SystemExit("the checkpoint does not hold a Beat This model")
    return out


def plain_hparams(ckpt):
    hp = ckpt.get("hyper_parameters", {}) if isinstance(ckpt, dict) else {}
    out = {}
    for k, v in (hp.items() if isinstance(hp, dict) else []):
        try:
            json.dumps(v)
            out[str(k)] = v
        except TypeError:
            pass
    return out


def write_mpnn(name, hparams, tensors):
    names = sorted(tensors)
    off, lst = 0, []
    for n in names:
        lst.append({"name": n, "shape": list(tensors[n].shape), "offset": off})
        off += tensors[n].size
    head = json.dumps({"schema": "mpe.nn-weights/1", "model": "beat_this", "name": name,
                       "hparams": hparams, "tensors": lst}, separators=(",", ":")).encode()
    out = bytearray(b"MPNN" + struct.pack("<II", 1, len(head)) + head)
    out += b"\0" * (-len(out) % 4)
    for n in names:
        out += np.ascontiguousarray(tensors[n], dtype="<f4").tobytes()
    return bytes(out)


def read_mpnn(path):
    b = open(path, "rb").read()
    hl = struct.unpack("<I", b[8:12])[0]
    head = json.loads(b[12:12 + hl])
    data = np.frombuffer(b[(12 + hl + 3) // 4 * 4:], dtype="<f4")
    return head, {t["name"]: data[t["offset"]:t["offset"] + int(np.prod(t["shape"]))].reshape(t["shape"])
                  for t in head["tensors"]}


def pin(sha):
    p = Path(__file__).resolve().parents[2] / "crates/mpe-beat/src/nn/weights.rs"
    s = p.read_text()
    s2, n = re.subn(r"pub const PINNED_SHA256: Option<&str> = [^;]*;",
                    f'pub const PINNED_SHA256: Option<&str> = Some("{sha}");', s)
    if n != 1:
        raise SystemExit(f"{p}: PINNED_SHA256 not found")
    p.write_text(s2)
    print(f"pinned in {p}")


def convert(src, dst, do_pin):
    ckpt = read_checkpoint(src)
    t = model_tensors(ckpt)
    data = write_mpnn(Path(src).stem, plain_hparams(ckpt), t)
    Path(dst).write_bytes(data)
    sha = hashlib.sha256(data).hexdigest()
    print(f"{len(t)} tensors, {sum(v.size for v in t.values())} values, {len(data)} bytes")
    print(sha)
    if do_pin:
        pin(sha)


def self_test(mpnn):
    """Write a checkpoint in torch.save's layout (no torch needed) and convert it back."""
    import tempfile
    import types

    head, tensors = read_mpnn(mpnn)
    torch = types.ModuleType("torch")
    utils = types.ModuleType("torch._utils")

    class FloatStorage:
        pass

    class LongStorage:
        pass

    def _rebuild_tensor_v2(*a):
        pass

    for obj, mod, nm in ((FloatStorage, "torch", "FloatStorage"), (LongStorage, "torch", "LongStorage"),
                         (_rebuild_tensor_v2, "torch._utils", "_rebuild_tensor_v2")):
        obj.__module__, obj.__qualname__ = mod, nm
    torch.FloatStorage, torch.LongStorage, utils._rebuild_tensor_v2 = FloatStorage, LongStorage, _rebuild_tensor_v2
    saved = {k: sys.modules.get(k) for k in ("torch", "torch._utils")}
    sys.modules["torch"], sys.modules["torch._utils"] = torch, utils
    storages = {}

    class T:
        def __init__(self, arr, kind):
            self.arr, self.kind = arr, kind

        def __reduce__(self):
            key = str(len(storages))
            storages[key] = self.arr
            st = _Store(key, self.kind, self.arr.size)
            # a transposed view checks stride handling: store Wᵀ contiguous, read back W
            if self.arr.ndim == 2:
                storages[key] = np.ascontiguousarray(self.arr.T)
                return (_rebuild_tensor_v2, (st, 0, self.arr.shape, (1, self.arr.shape[0]), False, collections.OrderedDict()))
            stride = tuple(int(s // self.arr.itemsize) for s in np.ascontiguousarray(self.arr).strides)
            return (_rebuild_tensor_v2, (st, 0, self.arr.shape, stride, False, collections.OrderedDict()))

    class _Store:
        def __init__(self, key, kind, n):
            self.key, self.kind, self.n = key, kind, n

    class P(pickle.Pickler):
        def persistent_id(self, obj):
            if isinstance(obj, _Store):
                return ("storage", obj.kind, obj.key, "cpu", obj.n)
            return None

    sd = collections.OrderedDict()
    for k, v in tensors.items():
        sd["model._orig_mod." + k] = T(np.array(v, dtype=np.float32), FloatStorage)
        if k.endswith("running_var"):
            sd["model._orig_mod." + k[: -len("running_var")] + "num_batches_tracked"] = T(np.array(7, dtype=np.int64), LongStorage)
    sd["loss.pos_weight"] = T(np.ones(2, dtype=np.float32), FloatStorage)
    ckpt = {"state_dict": sd, "hyper_parameters": dict(head.get("hparams") or {}), "epoch": 3}
    buf = io.BytesIO()
    P(buf, protocol=2).dump(ckpt)
    for k, v in saved.items():
        if v is None:
            sys.modules.pop(k, None)
        else:
            sys.modules[k] = v
    with tempfile.TemporaryDirectory() as d:
        ck = Path(d) / "x.ckpt"
        with zipfile.ZipFile(ck, "w") as z:
            z.writestr("x/data.pkl", buf.getvalue())
            for key, arr in storages.items():
                z.writestr(f"x/data/{key}", np.ascontiguousarray(arr).astype(arr.dtype.newbyteorder("<")).tobytes())
        back = model_tensors(read_checkpoint(ck))
    if sorted(back) != sorted(tensors):
        raise SystemExit("self-test FAIL: tensor names differ")
    for k, v in tensors.items():
        if back[k].shape != v.shape or not np.array_equal(back[k], v):
            raise SystemExit(f"self-test FAIL: {k}")
    print(f"self-test ok: {len(back)} tensors round-trip through a torch-layout checkpoint")


def main():
    a = sys.argv[1:]
    if len(a) == 2 and a[0] == "--self-test":
        return self_test(a[1])
    if len(a) in (2, 3) and (len(a) == 2 or a[2] == "--pin"):
        return convert(a[0], a[1], len(a) == 3)
    raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
