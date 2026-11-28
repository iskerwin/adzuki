"""Generate decimal test vectors from Python's decimal module (default context).

Usage: uv run gen_decimal_vectors.py OUT.json [--count N] [--seed S]

Each vector is [op, a, b, result]; operands are [sign, coefficient, exponent]
so they are exact, and the result is str(Decimal) or the exception name.
"""

import argparse
import json
import random
from decimal import Decimal, DivisionByZero, InvalidOperation


def operand(rng: random.Random) -> Decimal:
    kind = rng.random()
    if kind < 0.08:
        digits = "0"
    else:
        n = rng.choice([1, 1, 2, 3, 5, 8, 12, 20, 27, 28, 29, 30, 38])
        digits = str(rng.randrange(10 ** (n - 1), 10**n))
        if rng.random() < 0.2:
            digits = (digits[:-1] + "0" * rng.randint(1, 4))[:38]
    exp = rng.choice([0, 0, -1, -2, -2, -3, -5, -8, -12, -28, -30, 1, 3, 10])
    sign = rng.random() < 0.4
    return Decimal((int(sign), tuple(int(c) for c in digits), exp))


def triple(d: Decimal) -> list:
    t = d.as_tuple()
    return [t.sign, "".join(map(str, t.digits)), t.exponent]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--count", type=int, default=4000)
    ap.add_argument("--seed", type=int, default=1)
    a = ap.parse_args()
    rng = random.Random(a.seed)
    ops = {
        "add": lambda x, y: x + y,
        "sub": lambda x, y: x - y,
        "mul": lambda x, y: x * y,
        "div": lambda x, y: x / y,
        "neg": lambda x, y: -x,
        "plus": lambda x, y: +x,
        "str": lambda x, y: x,
        "cmp": lambda x, y: (x > y) - (x < y),
        "normalize": lambda x, y: x.normalize(),
        "scaleb": lambda x, y: x.scaleb(int(y.as_tuple().exponent)),
        "quantize": lambda x, y: x.quantize(y),
        "digits": lambda x, y: len(x.as_tuple().digits),
        "fixed": lambda x, y: format(x, "f"),
        "mul_f64": lambda x, y: x * Decimal(1 - float(str(y))),
    }
    out = []
    for _ in range(a.count):
        op = rng.choice(list(ops))
        x, y = operand(rng), operand(rng)
        if op == "div" and rng.random() < 0.3:
            # Exact quotients exercise the ideal-exponent path.
            y = Decimal(rng.choice(["2", "4", "5", "0.5", "8", "1.25", "10", "0.1"]))
            x = x * rng.choice([Decimal(1), Decimal(10), y])
        if op == "mul_f64":
            y = Decimal(rng.choice(["0.01", "0.05", "0.1", "-0.01", "0.333", "1E-5", "0.5", "2"]))
        if op == "quantize" and rng.random() < 0.7:
            # Quanta as tolerances produce them: 0.01, 1E+1, 0.005 ...
            y = Decimal(rng.choice(["0.01", "0.1", "1", "1E+1", "0.005", "0.0001", "1E-8", "0.5"]))
        try:
            r = ops[op](x, y)
            res = str(r)
        except DivisionByZero:
            res = "DivisionByZero"
        except InvalidOperation:
            res = "Undefined"
        out.append([op, triple(x), triple(y), res])
    with open(a.out, "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")


if __name__ == "__main__":
    main()
