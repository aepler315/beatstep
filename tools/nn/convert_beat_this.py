#!/usr/bin/env python3
"""Convert an official Beat This checkpoint (.ckpt) to our weights file (.mpnn), numpy only.

    python3 -I tools/nn/convert_beat_this.py small0.ckpt small0.mpnn [--pin]
    python3 -I tools/nn/convert_beat_this.py --self-test some.mpnn
    python3 -I tools/nn/convert_beat_this.py --bounds-test

The checkpoint is a PyTorch zip (data.pkl plus raw tensor storages). It is read with a
restricted unpickler that knows only the handful of names a tensor checkpoint needs; any
other class in the pickle becomes an inert placeholder, so loading runs no code from the
file. Keys lose the Lightning "model." prefix and torch.compile's "_orig_mod."; BatchNorm's
num_batches_tracked counters and anything outside the model are dropped. The checkpoint's
hyper_parameters that are plain JSON values are copied into the header's "hparams".

It prints the file's SHA-256. With --pin it also writes that hash into
crates/mpe-beat/src/nn/weights.rs (PINNED_SHA256), so the build trusts this file only.

--self-test writes a checkpoint in PyTorch's layout from an existing .mpnn (without torch),
converts it back and checks that every tensor round-trips; it then runs --bounds-test.

--bounds-test writes checkpoints whose tensor metadata (offset, size, strides) addresses
elements outside the tensor's storage and checks that each is refused, and that edge cases
inside the storage (empty tensors, zero strides, transposed views) still load.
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


class CheckpointError(ValueError):
    """A checkpoint the converter refuses."""


def _whole(v, what):
    if isinstance(v, bool) or not isinstance(v, (int, np.integer)):
        raise CheckpointError(f"tensor {what} {v!r} is not a whole number")
    return int(v)


def tensor_layout(offset, size, stride, n):
    """Checks a tensor's metadata against its storage of `n` elements and returns it as ints.

    as_strided builds whatever view it is asked for without looking at the allocation behind
    it, and copying that view reads it, so every element the offset, size and strides address
    must lie inside the storage before a view is made: the lowest is `offset` (strides are
    not negative) and the highest `offset + sum((size - 1) * stride)`.
    """
    try:
        size, stride = tuple(size), tuple(stride)
    except TypeError:
        raise CheckpointError("tensor size or stride is not a sequence") from None
    offset = _whole(offset, "offset")
    size = tuple(_whole(v, "size") for v in size)
    stride = tuple(_whole(v, "stride") for v in stride)
    if len(size) != len(stride):
        raise CheckpointError(f"tensor size {size} and stride {stride} differ in length")
    if offset < 0 or any(v < 0 for v in size) or any(v < 0 for v in stride):
        raise CheckpointError(f"negative tensor offset, size or stride (offset {offset}, size {size}, stride {stride})")
    if 0 in size:
        # addresses nothing; the offset may point just past the end, as torch allows
        if offset > n:
            raise CheckpointError(f"tensor offset {offset} lies past its storage of {n} elements")
        return offset, size, stride
    hi = offset + sum((d - 1) * st for d, st in zip(size, stride))
    if hi >= n:
        raise CheckpointError(f"tensor (offset {offset}, size {size}, stride {stride}) addresses elements "
                              f"{offset} to {hi}, outside its storage of {n} elements")
    # a dimension of size 1 never steps, so its stride (possibly huge) is not used
    return offset, size, tuple(0 if d == 1 else st for d, st in zip(size, stride))


def _rebuild_tensor_v2(storage, offset, size, stride, *rest):
    arr = storage[0] if isinstance(storage, tuple) and len(storage) == 1 else None
    if not isinstance(arr, np.ndarray) or arr.ndim != 1:
        raise CheckpointError("a tensor without a storage")
    offset, size, stride = tensor_layout(offset, size, stride, arr.size)
    if not size:
        return np.array(arr[offset])  # a 0-d array, not a numpy scalar
    if 0 in size:
        return np.zeros(size, dtype=arr.dtype)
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
    try:
        ckpt = read_checkpoint(src)
    except CheckpointError as e:
        raise SystemExit(f"{src}: {e}") from None
    t = model_tensors(ckpt)
    bad = [n for n, v in t.items() if not np.isfinite(v).all()]
    if bad:
        raise SystemExit(f"{src}: tensor {bad[0]} holds a value that is not a finite number")
    neg = [n for n, v in t.items() if n.endswith(".running_var") and (v < 0).any()]
    if neg:
        raise SystemExit(f"{src}: tensor {neg[0]} holds a negative variance")
    data = write_mpnn(Path(src).stem, plain_hparams(ckpt), t)
    Path(dst).write_bytes(data)
    sha = hashlib.sha256(data).hexdigest()
    print(f"{len(t)} tensors, {sum(v.size for v in t.values())} values, {len(data)} bytes")
    print(sha)
    if do_pin:
        pin(sha)


def write_torch_checkpoint(path, entries, hparams):
    """Writes a checkpoint in torch.save's zip layout without torch.

    `entries` maps state_dict keys to `(storage, offset, size, stride)`: the storage is a 1-D
    float32 or int64 array, written as its own record, and the rest is the tensor metadata
    as torch pickles it (not checked here, so tests can write malformed layouts).
    """
    import types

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
    kinds = {np.dtype(np.float32): FloatStorage, np.dtype(np.int64): LongStorage}
    storages = {}

    class _Store:
        def __init__(self, key, kind, n):
            self.key, self.kind, self.n = key, kind, n

    class T:
        def __init__(self, storage, offset, size, stride):
            self.storage, self.offset, self.size, self.stride = storage, offset, size, stride

        def __reduce__(self):
            key = str(len(storages))
            storages[key] = self.storage
            st = _Store(key, kinds[self.storage.dtype], self.storage.size)
            return (_rebuild_tensor_v2, (st, self.offset, self.size, self.stride, False, collections.OrderedDict()))

    class P(pickle.Pickler):
        def persistent_id(self, obj):
            if isinstance(obj, _Store):
                return ("storage", obj.kind, obj.key, "cpu", obj.n)
            return None

    sd = collections.OrderedDict((k, T(*v)) for k, v in entries.items())
    ckpt = {"state_dict": sd, "hyper_parameters": dict(hparams or {}), "epoch": 3}
    buf = io.BytesIO()
    saved = {k: sys.modules.get(k) for k in ("torch", "torch._utils")}
    sys.modules["torch"], sys.modules["torch._utils"] = torch, utils
    try:
        P(buf, protocol=2).dump(ckpt)
    finally:
        for k, v in saved.items():
            if v is None:
                sys.modules.pop(k, None)
            else:
                sys.modules[k] = v
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("x/data.pkl", buf.getvalue())
        for key, arr in storages.items():
            z.writestr(f"x/data/{key}", np.ascontiguousarray(arr).astype(arr.dtype.newbyteorder("<")).tobytes())


def _as_saved(arr):
    """`(storage, offset, size, stride)` for an array as torch.save would store it."""
    # a transposed view checks stride handling: store Wᵀ contiguous, read back W
    if arr.ndim == 2:
        return np.ascontiguousarray(arr.T).reshape(-1), 0, arr.shape, (1, arr.shape[0])
    # (np.ascontiguousarray makes a 0-d array 1-D; torch stores a scalar with no strides)
    c = np.ascontiguousarray(arr) if arr.ndim else arr
    return c.reshape(-1), 0, arr.shape, tuple(int(s // arr.itemsize) for s in c.strides)


def self_test(mpnn):
    """Write a checkpoint in torch.save's layout (no torch needed) and convert it back."""
    import tempfile

    head, tensors = read_mpnn(mpnn)
    entries = collections.OrderedDict()
    for k, v in tensors.items():
        entries["model._orig_mod." + k] = _as_saved(np.array(v, dtype=np.float32))
        if k.endswith("running_var"):
            entries["model._orig_mod." + k[: -len("running_var")] + "num_batches_tracked"] = \
                _as_saved(np.array(7, dtype=np.int64))
    entries["loss.pos_weight"] = _as_saved(np.ones(2, dtype=np.float32))
    with tempfile.TemporaryDirectory() as d:
        ck = Path(d) / "x.ckpt"
        write_torch_checkpoint(ck, entries, head.get("hparams"))
        back = model_tensors(read_checkpoint(ck))
    if sorted(back) != sorted(tensors):
        raise SystemExit("self-test FAIL: tensor names differ")
    for k, v in tensors.items():
        if back[k].shape != v.shape or not np.array_equal(back[k], v):
            raise SystemExit(f"self-test FAIL: {k}")
    refused = bounds_test(quiet=True)
    print(f"self-test ok: {len(back)} tensors round-trip through a torch-layout checkpoint; "
          f"{refused} out-of-storage layouts refused")


def bounds_test(quiet=False):
    """Tensor metadata that addresses elements outside its storage is refused before any view
    is made; layouts inside the storage still load."""
    import tempfile

    f32 = lambda n: np.arange(n, dtype=np.float32)  # noqa: E731
    bad = [
        ("past the end", f32(1), 0, (2,), (1,)),
        ("offset at the end", f32(4), 4, (1,), (1,)),
        ("offset past the end of a scalar", f32(4), 4, (), ()),
        ("2-D, last row past the end", f32(6), 1, (2, 3), (3, 1)),
        ("transposed, last column past the end", f32(6), 0, (3, 2), (1, 4)),
        ("stride steps past the end", f32(8), 0, (3,), (4,)),
        ("huge stride", f32(8), 0, (2,), (1 << 62,)),
        ("negative offset", f32(4), -1, (1,), (1,)),
        ("negative offset of a scalar", f32(4), -1, (), ()),
        ("negative stride", f32(4), 3, (2,), (-1,)),
        ("negative size", f32(4), 0, (-1,), (1,)),
        ("size and stride differ in length", f32(4), 0, (2, 2), (1,)),
        ("non-integer stride", f32(4), 0, (2,), (1.5,)),
        ("empty tensor offset past the end", f32(2), 3, (0, 2), (2, 1)),
    ]
    good = [
        ("exact fit", f32(6), 0, (2, 3), (3, 1), f32(6).reshape(2, 3)),
        ("transposed", f32(6), 0, (3, 2), (1, 3), f32(6).reshape(2, 3).T),
        ("offset to the last element", f32(6), 5, (1,), (1,), f32(6)[5:]),
        ("scalar", f32(3), 2, (), (), np.array(2, dtype=np.float32)),
        ("zero stride", f32(1), 0, (3,), (0,), np.zeros(3, dtype=np.float32)),
        ("size 1 with a huge stride", f32(2), 1, (1, 1), (1 << 62, 1), np.ones((1, 1), dtype=np.float32)),
        ("empty", f32(0), 0, (0, 3), (3, 1), np.zeros((0, 3), dtype=np.float32)),
    ]
    stem = np.zeros((2, 1, 4, 3), dtype=np.float32)
    with tempfile.TemporaryDirectory() as d:
        def load(name, layout):
            ck = Path(d) / "t.ckpt"
            entries = collections.OrderedDict([("model.frontend.stem.conv2d.weight", _as_saved(stem)),
                                               ("model.frontend.probe", layout)])
            write_torch_checkpoint(ck, entries, {})
            return model_tensors(read_checkpoint(ck))["frontend.probe"]

        for name, storage, off, size, stride in bad:
            try:
                load(name, (storage, off, size, stride))
            except CheckpointError as e:
                if not quiet:
                    print(f"refused ({name}): {e}")
                continue
            raise SystemExit(f"bounds-test FAIL: {name} was accepted")
        for name, storage, off, size, stride, want in good:
            got = load(name, (storage, off, size, stride))
            if got.shape != np.shape(want) or not np.array_equal(got, want):
                raise SystemExit(f"bounds-test FAIL: {name} read {got!r}, not {want!r}")
    if not quiet:
        print(f"bounds-test ok: {len(bad)} out-of-storage layouts refused, {len(good)} in-storage layouts read")
    return len(bad)


def main():
    a = sys.argv[1:]
    if len(a) == 2 and a[0] == "--self-test":
        return self_test(a[1])
    if a == ["--bounds-test"]:
        return bounds_test()
    if len(a) in (2, 3) and (len(a) == 2 or a[2] == "--pin"):
        return convert(a[0], a[1], len(a) == 3)
    raise SystemExit(__doc__)


if __name__ == "__main__":
    main()
