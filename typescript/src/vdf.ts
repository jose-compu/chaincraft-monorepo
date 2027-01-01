/** Sloth VDF — SPEC/features/crypto-vdf.md. */

export const P = BigInt(
  '64106875808534963770974826322234655855469213855659218736479077548818158667371',
);
const STEP_C = 0x9e3779b97f4a7c15n;
const EXP_RESIDUE = (P - 1n) / 2n;
const EXP_SQRT = (P + 1n) / 4n;

function seedInt(seed: Uint8Array): bigint {
  let n = 0n;
  for (const b of seed) n = (n << 8n) + BigInt(b);
  return n % P;
}

function modPow(base: bigint, exp: bigint, mod: bigint): bigint {
  let result = 1n;
  let b = ((base % mod) + mod) % mod;
  let e = exp;
  while (e > 0n) {
    if (e & 1n) result = (result * b) % mod;
    b = (b * b) % mod;
    e >>= 1n;
  }
  return result;
}

function isResidue(x: bigint): boolean {
  return modPow(x, EXP_RESIDUE, P) === 1n;
}

function slothStep(x: bigint): bigint {
  const u = (x + STEP_C) % P;
  if (u === 0n) return 0n;
  if (isResidue(u)) {
    const r = modPow(u, EXP_SQRT, P);
    return (r & 1n) === 1n ? P - r : r;
  }
  const r = modPow(P - u, EXP_SQRT, P);
  return (r & 1n) === 1n ? r : P - r;
}

export function evaluate(seed: Uint8Array, t: number): bigint {
  if (!Number.isSafeInteger(t) || t < 1) {
    throw new Error('t must be a positive integer');
  }
  let x = seedInt(seed);
  for (let i = 0; i < t; i++) x = slothStep(x);
  return x;
}

export function verify(seed: Uint8Array, t: number, proof: bigint): boolean {
  try {
    if (!Number.isSafeInteger(t) || t < 1 || proof < 0n || proof >= P) return false;
    const x = seedInt(seed);
    let y = proof;
    for (let i = 0; i < t; i++) {
      const sq = (y * y) % P;
      const u = (y & 1n) === 1n ? (P - sq) % P : sq;
      y = (u + P - STEP_C) % P;
    }
    return y === x;
  } catch {
    return false;
  }
}

export function proofToHex(proof: bigint): string {
  return proof === 0n ? '0' : proof.toString(16);
}

export function hexToProof(text: string): bigint {
  return BigInt('0x' + text);
}
