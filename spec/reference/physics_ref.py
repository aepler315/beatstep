"""Reference integer physics (spec 09-physics-reachability.md). Normative tick order.

All quantities are Python ints. U = units per tile, R = ticks per second.
Coordinates: x grows right, y grows UP. Player box is [x, x+w) x [y, y+h), (x, y) = bottom-left.
"""
from detcore import parse_decimal, round_div

U = 65536   # units per tile
R = 240     # physics ticks per second


def _speed(s):  # tiles/s -> units/tick
    n, d = parse_decimal(s)
    return round_div(n * U, d * R)


def _accel(s):  # tiles/s^2 -> units/tick^2
    n, d = parse_decimal(s)
    return round_div(n * U, d * R * R)


def _ticks(s):  # ms -> ticks
    n, d = parse_decimal(s)
    return round_div(n * R, d * 1000)


def _units(s):  # tiles -> units
    n, d = parse_decimal(s)
    return round_div(n * U, d)


def apex_units(v, g):
    """Apex height reached by a full-hold jump with launch velocity v and rising gravity g."""
    y, vy = 0, v
    best = 0
    while True:
        vy = vy - g
        if vy <= 0:
            return best
        y += vy
        best = max(best, y)


def normalize(spec: dict) -> dict:
    """PhysicsSpec (author units, decimal strings) -> PhysicsProfile (integers). Spec 09 sec 2."""
    p = {
        "run_speed": _speed(spec["run_speed_tps"]),
        "ground_accel": _accel(spec["ground_accel_tps2"]),
        "ground_decel": _accel(spec["ground_decel_tps2"]),
        "air_accel": _accel(spec["air_accel_tps2"]),
        "gravity_up": _accel(spec["gravity_up_tps2"]),
        "gravity_down": _accel(spec["gravity_down_tps2"]),
        "max_fall": _speed(spec["max_fall_tps"]),
        "coyote_ticks": _ticks(spec["coyote_ms"]),
        "jump_buffer_ticks": _ticks(spec["jump_buffer_ms"]),
        "air_jumps": int(spec["air_jumps"]),
        "hitbox_w": _units(spec["hitbox_w_tiles"]),
        "hitbox_h": _units(spec["hitbox_h_tiles"]),
    }
    mn, md = parse_decimal(spec["gravity_release_mult"])
    p["gravity_release"] = round_div(p["gravity_up"] * mn, md)
    target = _units(spec["jump_height_tiles"])
    v = p["gravity_up"]
    # smallest integer launch velocity whose discrete apex reaches the authored height
    lo, hi = 1, 1
    while apex_units(hi, p["gravity_up"]) < target:
        hi *= 2
    while lo < hi:
        mid = (lo + hi) // 2
        if apex_units(mid, p["gravity_up"]) >= target:
            hi = mid
        else:
            lo = mid + 1
    p["jump_velocity"] = lo
    return p


DEFAULT_SPEC = {
    "run_speed_tps": "8",
    "ground_accel_tps2": "120",
    "ground_decel_tps2": "160",
    "air_accel_tps2": "60",
    "gravity_up_tps2": "48",
    "gravity_down_tps2": "72",
    "gravity_release_mult": "3",
    "jump_height_tiles": "3.5",
    "max_fall_tps": "20",
    "coyote_ms": "80",
    "jump_buffer_ms": "100",
    "air_jumps": 0,
    "hitbox_w_tiles": "0.75",
    "hitbox_h_tiles": "1.5",
}


class World:
    """Tile world. solid/oneway/hazard are sets of (tx, ty). kill_y in units."""

    def __init__(self, solid=(), oneway=(), hazard=(), kill_y=-20 * U):
        self.solid = set(solid)
        self.oneway = set(oneway)
        self.hazard = set(hazard)
        self.kill_y = kill_y


class Body:
    __slots__ = ("x", "y", "vx", "vy", "grounded", "coyote", "buffer", "air_left", "dead", "prev_jump_held")

    def __init__(self, x, y, grounded=True, air_left=0):
        self.x, self.y, self.vx, self.vy = x, y, 0, 0
        self.grounded = grounded
        self.coyote = 0
        self.buffer = 0
        self.air_left = air_left
        self.dead = False
        self.prev_jump_held = False

    def snapshot(self):
        return [self.x, self.y, self.vx, self.vy, 1 if self.grounded else 0]


def _col(x):
    return x // U  # floor division, correct for negatives


def step(b: Body, p: dict, w: World, left: bool, right: bool, jump_held: bool):
    """Advance one tick. Order is normative (spec 09 sec 3)."""
    if b.dead:
        return
    jump_edge = jump_held and not b.prev_jump_held
    b.prev_jump_held = jump_held
    # 1. horizontal velocity
    direction = (1 if right else 0) - (1 if left else 0)
    target = direction * p["run_speed"]
    if b.grounded:
        a = p["ground_accel"] if direction != 0 else p["ground_decel"]
    else:
        a = p["air_accel"]
    if b.vx < target:
        b.vx = min(b.vx + a, target)
    elif b.vx > target:
        b.vx = max(b.vx - a, target)
    # 2. jump
    if jump_edge:
        b.buffer = p["jump_buffer_ticks"] + 1
    if b.buffer > 0:
        if b.grounded or b.coyote > 0:
            b.vy = p["jump_velocity"]
            b.grounded = False
            b.coyote = 0
            b.buffer = 0
        elif jump_edge and b.air_left > 0:
            b.vy = p["jump_velocity"]
            b.air_left -= 1
            b.buffer = 0
    if b.buffer > 0:
        b.buffer -= 1
    # 3. gravity (skipped while standing on ground)
    if not b.grounded:
        if b.vy > 0:
            g = p["gravity_up"] if jump_held else p["gravity_release"]
        else:
            g = p["gravity_down"]
        b.vy = max(b.vy - g, -p["max_fall"])
    # 4. move x then y with swept tile collision
    _move_x(b, p, w)
    landed = _move_y(b, p, w)
    # 5. ground state
    was_grounded = b.grounded
    b.grounded = landed or (b.vy <= 0 and _floor_below(b, p, w))
    if b.grounded:
        b.vy = 0
        b.air_left = p["air_jumps"]
        b.coyote = p["coyote_ticks"]
    elif was_grounded:
        b.coyote = p["coyote_ticks"]  # walked off a ledge: coyote time starts now
    elif b.coyote > 0:
        b.coyote -= 1
    # 6. death
    if b.y < w.kill_y or _overlaps(b, p, w.hazard):
        b.dead = True


def _rows(b, p):
    return range(_col(b.y), _col(b.y + p["hitbox_h"] - 1) + 1)


def _cols(b, p):
    return range(_col(b.x), _col(b.x + p["hitbox_w"] - 1) + 1)


def _move_x(b, p, w):
    dx = b.vx
    if dx == 0:
        return
    rows = _rows(b, p)
    if dx > 0:
        edge = b.x + p["hitbox_w"] - 1
        for c in range(_col(edge) + 1, _col(edge + dx) + 1):
            if any((c, r) in w.solid for r in rows):
                b.x = c * U - p["hitbox_w"]
                b.vx = 0
                return
    else:
        for c in range(_col(b.x) - 1, _col(b.x + dx) - 1, -1):
            if any((c, r) in w.solid for r in rows):
                b.x = (c + 1) * U
                b.vx = 0
                return
    b.x += dx


def _move_y(b, p, w):
    dy = b.vy
    if dy == 0:
        return False
    cols = _cols(b, p)
    if dy < 0:
        for r in range(_col(b.y) - 1, _col(b.y + dy) - 1, -1):
            if any((c, r) in w.solid or (c, r) in w.oneway for c in cols):
                b.y = (r + 1) * U
                b.vy = 0
                return True
    else:
        top = b.y + p["hitbox_h"] - 1
        for r in range(_col(top) + 1, _col(top + dy) + 1):
            if any((c, r) in w.solid for c in cols):
                b.y = r * U - p["hitbox_h"]
                b.vy = 0
                return False
    b.y += dy
    return False


def _floor_below(b, p, w):
    if b.y % U != 0:
        return False
    r = b.y // U - 1
    return any((c, r) in w.solid or (c, r) in w.oneway for c in _cols(b, p))


def _overlaps(b, p, tiles):
    return any((c, r) in tiles for c in _cols(b, p) for r in _rows(b, p))


def free_flight(p: dict, hold: int, max_drop_tiles: int = 12):
    """Trajectory of a jump from flat ground at full run speed, no world collision.

    Returns list of (dx, dy, vy) after each tick t = 1..; tick 0 is the jump tick itself.
    hold = number of ticks jump stays held, counting the jump tick (hold >= 1).
    """
    b = Body(0, 0, grounded=True)
    b.vx = p["run_speed"]
    w = World(kill_y=-(10 ** 12))
    out = []
    t = 0
    while True:
        held = t < hold
        step(b, p, w, False, True, held)
        out.append((b.x, b.y, b.vy))
        t += 1
        if b.y < -max_drop_tiles * U:
            return out


def full_hold_ticks(p):
    """Ticks until a held jump stops rising; holding longer changes nothing."""
    v, t = p["jump_velocity"], 0
    while v > 0:
        v -= p["gravity_up"]
        t += 1
    return t


def landing_tick(traj, dy_units):
    """First tick index (1-based count of ticks after takeoff) at which a falling body reaches height dy_units.

    The world would stop it exactly on the platform top that tick. Returns None if never.
    """
    peak = max(y for _, y, _ in traj)
    if dy_units > peak:
        return None
    passed_apex = False
    for i, (_, y, vy) in enumerate(traj):
        if vy <= 0:
            passed_apex = True
        if passed_apex and y <= dy_units:
            return i + 1
    return None


def solve_beat_jump(p, flight_target_ticks, dy_min_tiles=-8, dy_max_tiles=None):
    """Beat-locked jump solver (spec 10 sec 5.3). Returns best (hold, dy_tiles, land_ticks).

    Minimise |land - target|; ties: larger hold, then |dy| smaller, then dy higher.
    """
    hmax = full_hold_ticks(p)
    best = None
    for hold in range(1, hmax + 1):
        traj = free_flight(p, hold, max_drop_tiles=-dy_min_tiles + 2)
        peak_tiles = max(y for _, y, _ in traj) // U
        top = peak_tiles if dy_max_tiles is None else min(peak_tiles, dy_max_tiles)
        for dy in range(dy_min_tiles, top + 1):
            land = landing_tick(traj, dy * U)
            if land is None:
                continue
            key = (abs(land - flight_target_ticks), -hold, abs(dy), -dy)
            if best is None or key < best[0]:
                best = (key, hold, dy, land)
    if best is None:
        return None
    return best[1], best[2], best[3]
