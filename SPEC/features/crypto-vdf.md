# crypto.vdf

**Release:** 1.23.1

Sloth VDF: sequential modular square roots interleaved with a non-multiplicative
permutation, verified by modular squaring.

Evaluate is intentionally slow. Verify is the same number of cheaper squarings.
The prime, the input encoding, the per-step additive constant, and the
parity-encoded square root bijection are fixed so three languages produce the
same unique proof for the same `(seed, t)`.

## Parameters

```
p = 64106875808534963770974826322234655855469213855659218736479077548818158667371
c = 11400714819323198485  (0x9e3779b97f4a7c15)
```

`p ≡ 3 (mod 4)`, so a square root of a quadratic residue `u` is
`u^((p+1)/4) mod p`, and `-1` is a quadratic non-residue.

`t` is a positive integer. Production delays use large `t`. Vectors use small `t`.

## Evaluate

Each round applies `sigma(x) = (x + c) mod p` followed by the parity-encoded
square-root bijection `tau(u)` on `Z_p`:

```
x = int_be(seed) mod p
for i in 1..t:
    u = (x + c) mod p
    if u == 0:
        x = 0
    else if is_residue(u):
        r = u^((p+1)/4) mod p
        x = r if r is even else p - r
    else:
        r = (p - u)^((p+1)/4) mod p
        x = r if r is odd else p - r
proof = x
```

`int_be` is the seed bytes interpreted as an unsigned big-endian integer.
`is_residue(u)` is `u^((p-1)/2) mod p == 1`. Because addition of `c` in `Z_p`
does not commute with exponentiation in `F_p*`, `t` rounds cannot be collapsed
into a single exponentiation.

## Verify

Invert `tau` then `sigma` at each step using only modular squaring and parity:

```
x = int_be(seed) mod p
y = proof
for i in 1..t:
    if y is even:
        y = y^2 mod p
    else:
        y = (-y^2) mod p
    y = (y - c) mod p
accept if y == x
```

## Encoding

`proof` is lowercase hex of the big-endian integer, no `0x`, no leading zeros
unless the value is `0` (then `0`). `t` is a canonical-JSON integer.

`conformance/vectors/vdf.json` pins evaluate and reject cases, including
rejection of the collapsed-exponent shortcut.
