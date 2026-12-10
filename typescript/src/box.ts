/** X25519 sealed box — SPEC/features/crypto-box.md. */

import { x25519 } from '@noble/curves/ed25519.js';
import { chacha20poly1305 } from '@noble/ciphers/chacha.js';

const KEY_LEN = 32;
const NONCE_LEN = 12;
const TAG_LEN = 16;

function requireLen(name: string, data: Uint8Array, size: number): void {
  if (data.length !== size) {
    throw new Error(`${name} must be ${size} bytes`);
  }
}

function shared(senderSecret: Uint8Array, recipientPublic: Uint8Array): Uint8Array {
  const bytes = x25519.getSharedSecret(senderSecret, recipientPublic);
  if (bytes.every((b) => b === 0)) {
    throw new Error('zero shared secret');
  }
  return bytes;
}

export function publicKey(secret: Uint8Array): Uint8Array {
  requireLen('secret', secret, KEY_LEN);
  return x25519.getPublicKey(secret);
}

export function seal(
  plaintext: Uint8Array,
  nonce: Uint8Array,
  recipientPublic: Uint8Array,
  senderSecret: Uint8Array,
  aad: Uint8Array = new Uint8Array(),
): Uint8Array {
  requireLen('sender secret', senderSecret, KEY_LEN);
  requireLen('recipient public', recipientPublic, KEY_LEN);
  requireLen('nonce', nonce, NONCE_LEN);
  const key = shared(senderSecret, recipientPublic);
  const cipher = chacha20poly1305(key, nonce, aad);
  const sealed = cipher.encrypt(plaintext);
  const out = new Uint8Array(NONCE_LEN + sealed.length);
  out.set(nonce, 0);
  out.set(sealed, NONCE_LEN);
  return out;
}

export function openBox(
  boxBytes: Uint8Array,
  senderPublic: Uint8Array,
  recipientSecret: Uint8Array,
  aad: Uint8Array = new Uint8Array(),
): Uint8Array | null {
  requireLen('recipient secret', recipientSecret, KEY_LEN);
  requireLen('sender public', senderPublic, KEY_LEN);
  if (boxBytes.length < NONCE_LEN + TAG_LEN) {
    return null;
  }
  const nonce = boxBytes.subarray(0, NONCE_LEN);
  const payload = boxBytes.subarray(NONCE_LEN);
  let key: Uint8Array;
  try {
    key = shared(recipientSecret, senderPublic);
  } catch {
    return null;
  }
  const cipher = chacha20poly1305(key, nonce, aad);
  try {
    return cipher.decrypt(payload);
  } catch {
    return null;
  }
}