#!/usr/bin/env python3
"""Constants for the closed-form FFT error bound (Morlet/FftError.lean, `fft_error_closed`, issue #749).

For binary64 (u = 2^-53, eta = 2^-1075), r = 1.4142135623731 (r^2 >= 2) and a twiddle-table accuracy tau = 2^-50,
pick L and H slightly above cB/2 and cC/2 and check the theorem's two conditions exactly, with rational arithmetic,
for every m <= M_MAX:

    (cA - 2) * m * L + cB <= 2 * L        (cA - 2) * m * H + cC <= 2 * H

The conditions get harder as m grows, so checking m = M_MAX covers every smaller m. The Rust test
`fft_error_is_within_the_proved_bound` (crates/morlet-core/src/envelope.rs) uses the printed upper bounds of L and H.
"""
from fractions import Fraction as Q
import math
import sys

M_MAX = 17
u = Q(1, 2**53)
eta = Q(1, 2**1075)
r = Q(14142135623731, 10**13)
tau = Q(1, 2**50)
assert r * r >= 2

kap = u * (1 + tau) + tau + (1 + u) * (r * u * (1 + tau))
cA = (1 + u) * (2 + kap)
cB = 2 * u + (1 + u) * kap
cC = (1 + u) * (r * eta * (3 + 2 * u)) + r * eta

slack = 1 + Q(1, 2**40)
L = cB / 2 * slack
H = cC / 2 * slack
for m in range(M_MAX + 1):
    assert (cA - 2) * m * L + cB <= 2 * L, m
    assert (cA - 2) * m * H + cC <= 2 * H, m


def f64_up(q: Q) -> float:
    """The smallest double >= q (q > 0)."""
    f = float(q)
    while Q(f) < q:
        f = math.nextafter(f, math.inf)
    return f


print(f"L = {float(L / u):.6f} u, as f64 upper bound: {f64_up(L).hex()}")
print(f"H = {float(H / eta):.6f} eta (below the smallest subnormal; the Rust test uses 2^-1073)")
print(f"conditions hold for every m <= {M_MAX}")
if "--check" in sys.argv:
    # the constant the Rust test uses
    assert f64_up(L).hex() == "0x1.8d413ccd00053p-51", f64_up(L).hex()
    assert H <= Q(1, 2**1073)
