# crypto.box

**Release:** 1.15.0

Pedagogical sealed box for payload encryption. X25519 key agreement and
ChaCha20-Poly1305 AEAD. This is **not** NaCl `crypto_box` (XSalsa20 and
HSalsa20). There is no HKDF. Ciphertext bytes are normative.

## Keys

Keys are X25519, RFC 7748. A secret is 32 bytes. Implementations clamp inside
X25519. `public_key(secret)` is `X25519(secret, basepoint 9)`, 32-byte
little-endian.

RFC 7748 section 6.1 test vectors:

| Party | Secret (hex) | Public (hex) |
|---|---|---|
| Alice | `77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a` | `8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a` |
| Bob | `5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb` | `de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f` |
| Alice × Bob | shared `4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742` | |

`shared = X25519(sender_secret, recipient_public)`. If `shared` is 32 zero
bytes, sealing fails.

## AEAD

The AEAD key is `shared` itself. AEAD is ChaCha20-Poly1305, RFC 8439: 12-byte
nonce, 16-byte tag appended after ciphertext, associated data as given (empty
is valid).

`seal` output is `nonce || ciphertext || tag`. The caller supplies the nonce.
There is no RNG inside `seal`.

`open_box` reads the nonce from the first 12 bytes.

## API behaviour

| Condition | Python | Rust | TypeScript |
|---|---|---|---|
| Authentication failure, short buffer, zero shared secret, wrong AAD | `None` / no plaintext | `Err` | `null` |
| Wrong secret/public/nonce length | `ValueError` | `Err` | `throw` |
| Seal with zero shared secret | fails (no output) | `Err` | `throw` |

Verification and decryption MUST NOT panic or throw on malformed ciphertext
inputs beyond length checks on keys and nonce.

## Hex on the wire

Lowercase hex, even length, no `0x` prefix, same rule as `crypto-ecdsa.md`.

`conformance/vectors/crypto-box.json` pins RFC 7748 keys, round-trips, and
failure cases.