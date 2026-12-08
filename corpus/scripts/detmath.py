"""Float helpers that use only + - * / and comparisons, so the corpus renders to the same
bytes on every platform (CPython's math module calls the platform libm)."""

PI = 3.141592653589793
TWO_PI = 2.0 * PI
LN2 = 0.6931471805599453


def sin(x):
    # reduce to [-pi, pi], then to [-pi/2, pi/2], then a 13th-order Taylor polynomial
    k = int(x / TWO_PI)
    x = x - k * TWO_PI
    if x > PI:
        x -= TWO_PI
    elif x < -PI:
        x += TWO_PI
    if x > PI / 2:
        x = PI - x
    elif x < -PI / 2:
        x = -PI - x
    x2 = x * x
    t = x
    s = x
    for n in range(1, 8):
        t = -t * x2 / ((2 * n) * (2 * n + 1))
        s += t
    return s


def cos(x):
    return sin(x + PI / 2)


def exp(x):
    # exp(x) = 2^k * exp(r), |r| <= ln2/2, Taylor to 16 terms
    k = int(x / LN2 + (0.5 if x >= 0 else -0.5))
    r = x - k * LN2
    s = 1.0
    t = 1.0
    for n in range(1, 17):
        t = t * r / n
        s += t
    p = 1.0
    if k >= 0:
        for _ in range(k):
            p *= 2.0
    else:
        for _ in range(-k):
            p *= 0.5
    return s * p


def db_to_amp(db):
    # 10^(db/20) = exp(db * ln10 / 20)
    return exp(db * 2.302585092994046 / 20.0)
