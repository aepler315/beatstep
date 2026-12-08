"""Reference implementation of the deterministic core primitives (spec 04-determinism.md).

Normative where 04-determinism.md says so. Pure Python, integers only, no floats.
Run `python3 -I make_vectors.py` from this folder to regenerate ../vectors/*.json.
"""
import hashlib
import json

MASK64 = (1 << 64) - 1
MASK32 = (1 << 32) - 1
PCG_MULT = 6364136223846793005


class Pcg32:
    """PCG32 XSH-RR 64/32 (O'Neill 2014), seeded exactly like pcg32_srandom_r."""

    def __init__(self, initstate: int, initseq: int):
        self.state = 0
        self.inc = ((initseq << 1) | 1) & MASK64
        self.next_u32()
        self.state = (self.state + initstate) & MASK64
        self.next_u32()

    def next_u32(self) -> int:
        old = self.state
        self.state = (old * PCG_MULT + self.inc) & MASK64
        xorshifted = (((old >> 18) ^ old) >> 27) & MASK32
        rot = old >> 59
        return ((xorshifted >> rot) | (xorshifted << ((-rot) & 31))) & MASK32

    def below(self, bound: int) -> int:
        """Uniform integer in [0, bound), bound in [1, 2^32). Rejection as pcg32_boundedrand_r."""
        if not (1 <= bound <= MASK32):
            raise ValueError("bound out of range")
        threshold = ((1 << 32) - bound) % bound
        while True:
            r = self.next_u32()
            if r >= threshold:
                return r % bound

    def weighted(self, weights) -> int:
        """Index chosen with probability w_i / sum(w). Weights are non-negative ints, sum >= 1."""
        total = sum(weights)
        if total <= 0:
            raise ValueError("weights sum to zero")
        r = self.below(total)
        acc = 0
        for i, w in enumerate(weights):
            acc += w
            if r < acc:
                return i
        raise AssertionError("unreachable")

    def shuffle(self, items):
        """Fisher-Yates from the end, in place, returns items."""
        for i in range(len(items) - 1, 0, -1):
            j = self.below(i + 1)
            items[i], items[j] = items[j], items[i]
        return items


def jcs(obj) -> bytes:
    """RFC 8785 canonical JSON for the integer-only subset used by this engine.

    Artifacts never contain floats, so number serialization reduces to decimal integers.
    Keys sorted by UTF-16 code units (RFC 8785 sec 3.2.3); for ASCII keys this equals byte order.
    """
    def enc(o):
        if o is None:
            return "null"
        if o is True:
            return "true"
        if o is False:
            return "false"
        if isinstance(o, int):
            if abs(o) > (1 << 53) - 1:
                raise ValueError("integer outside I-JSON safe range; encode as string")
            return str(o)
        if isinstance(o, float):
            raise TypeError("floats are forbidden in canonical artifacts")
        if isinstance(o, str):
            return json.dumps(o, ensure_ascii=False)
        if isinstance(o, list):
            return "[" + ",".join(enc(x) for x in o) + "]"
        if isinstance(o, dict):
            keys = sorted(o.keys(), key=lambda k: k.encode("utf-16-be"))
            return "{" + ",".join(json.dumps(k, ensure_ascii=False) + ":" + enc(o[k]) for k in keys) + "}"
        raise TypeError(type(o))
    return enc(obj).encode("utf-8")


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def content_id(obj) -> str:
    return "sha256:" + sha256_hex(jcs(obj))


def derive_seed(level_key_hex: str, domain: str, index: int = 0):
    """Domain-separated PRNG seed. Returns (initstate, initseq) for Pcg32.

    digest = SHA-256( ascii("mpe/seed/v1\\0") || hex-decoded level key || ascii(domain) || 0x00 || u32be(index) )
    initstate = first 8 bytes big-endian, initseq = next 8 bytes big-endian.
    """
    h = hashlib.sha256()
    h.update(b"mpe/seed/v1\x00")
    h.update(bytes.fromhex(level_key_hex))
    h.update(domain.encode("ascii"))
    h.update(b"\x00")
    h.update(index.to_bytes(4, "big"))
    d = h.digest()
    return int.from_bytes(d[0:8], "big"), int.from_bytes(d[8:16], "big")


def round_div(num: int, den: int) -> int:
    """Integer division rounding half away from zero. den > 0."""
    if den <= 0:
        raise ValueError("den must be positive")
    q, r = divmod(abs(num), den)
    if 2 * r >= den:
        q += 1
    return q if num >= 0 else -q


def parse_decimal(s: str):
    """Parse an authored decimal string like "8", "-2.5", "0.125" into (numerator, denominator)."""
    s = s.strip()
    neg = s.startswith("-")
    if neg or s.startswith("+"):
        s = s[1:]
    if "." in s:
        ip, fp = s.split(".", 1)
    else:
        ip, fp = s, ""
    if not (ip + fp).isdigit() or len(fp) > 6:
        raise ValueError("decimal must be digits with at most 6 fractional digits: %r" % s)
    den = 10 ** len(fp)
    num = int(ip or "0") * den + int(fp or "0")
    return (-num if neg else num), den


def sample_to_tick(sample: int, sample_rate: int = 22050, tick_hz: int = 240) -> int:
    """Nearest game tick for an analysis sample index (half rounds up). Spec 04 sec 3."""
    return (2 * sample * tick_hz + sample_rate) // (2 * sample_rate)
