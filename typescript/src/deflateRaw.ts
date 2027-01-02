/** Pure-TypeScript browser-safe RFC 1951 raw DEFLATE / INFLATE. */

import { ProtocolError } from './errors.ts';

const LEN_BASE = [
  3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67,
  83, 99, 115, 131, 163, 195, 227, 258,
];
const LEN_EXTRA = [
  0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5,
  5, 5, 0,
];
const DIST_BASE = [
  1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769,
  1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA = [
  0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11,
  11, 12, 12, 13, 13,
];
const CL_ORDER = [
  16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

interface HuffTree {
  counts: Int32Array;
  symbols: Int32Array;
  maxBits: number;
}

function buildHuffTree(lengths: number[] | Uint8Array): HuffTree {
  const counts = new Int32Array(16);
  let maxBits = 0;
  for (let i = 0; i < lengths.length; i++) {
    const len = lengths[i]!;
    if (len > 15) throw new ProtocolError('invalid Huffman code length');
    if (len > 0) {
      counts[len] = (counts[len] ?? 0) + 1;
      if (len > maxBits) maxBits = len;
    }
  }
  const offsets = new Int32Array(16);
  let total = 0;
  for (let bits = 1; bits <= 15; bits++) {
    offsets[bits] = total;
    total += counts[bits]!;
  }
  const symbols = new Int32Array(total);
  for (let sym = 0; sym < lengths.length; sym++) {
    const len = lengths[sym]!;
    if (len > 0) {
      symbols[offsets[len]!] = sym;
      offsets[len] = offsets[len]! + 1;
    }
  }
  return { counts, symbols, maxBits };
}

const FIXED_LIT_LENGTHS = new Uint8Array(288);
for (let i = 0; i <= 143; i++) FIXED_LIT_LENGTHS[i] = 8;
for (let i = 144; i <= 255; i++) FIXED_LIT_LENGTHS[i] = 9;
for (let i = 256; i <= 279; i++) FIXED_LIT_LENGTHS[i] = 7;
for (let i = 280; i <= 287; i++) FIXED_LIT_LENGTHS[i] = 8;
const FIXED_DIST_LENGTHS = new Uint8Array(32).fill(5);

const FIXED_LIT_TREE = buildHuffTree(FIXED_LIT_LENGTHS);
const FIXED_DIST_TREE = buildHuffTree(FIXED_DIST_LENGTHS);

class BitReader {
  private readonly data: Uint8Array;
  private bytePos = 0;
  private bitBuf = 0;
  private bitCount = 0;

  constructor(data: Uint8Array) {
    this.data = data;
  }

  readBits(n: number): number {
    while (this.bitCount < n) {
      if (this.bytePos >= this.data.length) {
        throw new ProtocolError('truncated raw DEFLATE stream');
      }
      this.bitBuf |= this.data[this.bytePos++]! << this.bitCount;
      this.bitCount += 8;
    }
    const val = this.bitBuf & ((1 << n) - 1);
    this.bitBuf >>>= n;
    this.bitCount -= n;
    return val;
  }

  alignToByte(): void {
    this.bitBuf = 0;
    this.bitCount = 0;
  }

  readUint16LE(): number {
    this.alignToByte();
    if (this.bytePos + 2 > this.data.length) {
      throw new ProtocolError('truncated raw DEFLATE stored header');
    }
    const v = this.data[this.bytePos]! | (this.data[this.bytePos + 1]! << 8);
    this.bytePos += 2;
    return v;
  }

  readBytes(n: number): Uint8Array {
    this.alignToByte();
    if (this.bytePos + n > this.data.length) {
      throw new ProtocolError('truncated raw DEFLATE stored block');
    }
    const slice = this.data.subarray(this.bytePos, this.bytePos + n);
    this.bytePos += n;
    return slice;
  }

  decodeSymbol(tree: HuffTree): number {
    let code = 0;
    let first = 0;
    let index = 0;
    for (let len = 1; len <= tree.maxBits; len++) {
      code |= this.readBits(1);
      const count = tree.counts[len]!;
      if (code - count < first) {
        return tree.symbols[index + (code - first)]!;
      }
      index += count;
      first = (first + count) << 1;
      code <<= 1;
    }
    throw new ProtocolError('invalid Huffman symbol in raw DEFLATE stream');
  }

  ensureNoTrailing(): void {
    // Discard remaining padding bits in current byte only; any full unread byte is trailing data.
    if (this.bytePos !== this.data.length) {
      throw new ProtocolError('trailing data after raw DEFLATE stream');
    }
  }
}

export function decompressRawDeflate(data: Uint8Array, expectedLen: number): Uint8Array {
  if (expectedLen < 0) {
    throw new ProtocolError('expectedLen must be >= 0');
  }
  const reader = new BitReader(data);
  const out = new Uint8Array(expectedLen);
  let outPos = 0;

  let bfinal = 0;
  while (bfinal === 0) {
    bfinal = reader.readBits(1);
    const btype = reader.readBits(2);
    if (btype === 0) {
      const len = reader.readUint16LE();
      const nlen = reader.readUint16LE();
      if ((len ^ 0xffff) !== nlen) {
        throw new ProtocolError('invalid raw DEFLATE stored block length');
      }
      if (outPos + len > expectedLen) {
        throw new ProtocolError('decompressed data exceeds advertised original length');
      }
      const chunk = reader.readBytes(len);
      out.set(chunk, outPos);
      outPos += len;
    } else if (btype === 1 || btype === 2) {
      let litTree = FIXED_LIT_TREE;
      let distTree = FIXED_DIST_TREE;
      if (btype === 2) {
        const hlit = reader.readBits(5) + 257;
        const hdist = reader.readBits(5) + 1;
        const hclen = reader.readBits(4) + 4;
        const clLengths = new Uint8Array(19);
        for (let i = 0; i < hclen; i++) {
          clLengths[CL_ORDER[i]!] = reader.readBits(3);
        }
        const clTree = buildHuffTree(clLengths);
        const total = hlit + hdist;
        const lengths = new Uint8Array(total);
        let idx = 0;
        while (idx < total) {
          const sym = reader.decodeSymbol(clTree);
          if (sym < 16) {
            lengths[idx++] = sym;
          } else if (sym === 16) {
            if (idx === 0) throw new ProtocolError('invalid repeat code in dynamic Huffman');
            const rep = reader.readBits(2) + 3;
            const prev = lengths[idx - 1]!;
            for (let r = 0; r < rep && idx < total; r++) lengths[idx++] = prev;
          } else if (sym === 17) {
            const rep = reader.readBits(3) + 3;
            for (let r = 0; r < rep && idx < total; r++) lengths[idx++] = 0;
          } else if (sym === 18) {
            const rep = reader.readBits(7) + 11;
            for (let r = 0; r < rep && idx < total; r++) lengths[idx++] = 0;
          } else {
            throw new ProtocolError('invalid code length symbol');
          }
        }
        litTree = buildHuffTree(lengths.subarray(0, hlit));
        distTree = buildHuffTree(lengths.subarray(hlit));
      }
      while (true) {
        const sym = reader.decodeSymbol(litTree);
        if (sym < 256) {
          if (outPos + 1 > expectedLen) {
            throw new ProtocolError('decompressed data exceeds advertised original length');
          }
          out[outPos++] = sym;
        } else if (sym === 256) {
          break;
        } else {
          const lenIdx = sym - 257;
          if (lenIdx < 0 || lenIdx >= LEN_BASE.length) {
            throw new ProtocolError('invalid length symbol');
          }
          const length = LEN_BASE[lenIdx]! + reader.readBits(LEN_EXTRA[lenIdx]!);
          const distSym = reader.decodeSymbol(distTree);
          if (distSym < 0 || distSym >= DIST_BASE.length) {
            throw new ProtocolError('invalid distance symbol');
          }
          const dist = DIST_BASE[distSym]! + reader.readBits(DIST_EXTRA[distSym]!);
          if (dist > outPos) {
            throw new ProtocolError('invalid back-reference distance');
          }
          if (outPos + length > expectedLen) {
            throw new ProtocolError('decompressed data exceeds advertised original length');
          }
          for (let i = 0; i < length; i++) {
            out[outPos] = out[outPos - dist]!;
            outPos++;
          }
        }
      }
    } else {
      throw new ProtocolError('invalid raw DEFLATE block type');
    }
  }

  reader.ensureNoTrailing();
  if (outPos !== expectedLen) {
    throw new ProtocolError('decompressed length mismatch');
  }
  return out;
}

function reverseBits(val: number, bits: number): number {
  let res = 0;
  for (let i = 0; i < bits; i++) {
    res = (res << 1) | ((val >>> i) & 1);
  }
  return res;
}

const FIXED_LIT_CODES = new Uint16Array(288);
const FIXED_LIT_BITS = new Uint8Array(288);
for (let i = 0; i <= 143; i++) {
  FIXED_LIT_CODES[i] = reverseBits(0x30 + i, 8);
  FIXED_LIT_BITS[i] = 8;
}
for (let i = 144; i <= 255; i++) {
  FIXED_LIT_CODES[i] = reverseBits(0x190 + (i - 144), 9);
  FIXED_LIT_BITS[i] = 9;
}
for (let i = 256; i <= 279; i++) {
  FIXED_LIT_CODES[i] = reverseBits(i - 256, 7);
  FIXED_LIT_BITS[i] = 7;
}
for (let i = 280; i <= 287; i++) {
  FIXED_LIT_CODES[i] = reverseBits(0xc0 + (i - 280), 8);
  FIXED_LIT_BITS[i] = 8;
}

class BitWriter {
  private bytes: number[] = [];
  private bitBuf = 0;
  private bitCount = 0;

  writeBits(val: number, bits: number): void {
    this.bitBuf |= val << this.bitCount;
    this.bitCount += bits;
    while (this.bitCount >= 8) {
      this.bytes.push(this.bitBuf & 0xff);
      this.bitBuf >>>= 8;
      this.bitCount -= 8;
    }
  }

  finish(): Uint8Array {
    if (this.bitCount > 0) {
      this.bytes.push(this.bitBuf & 0xff);
      this.bitBuf = 0;
      this.bitCount = 0;
    }
    return new Uint8Array(this.bytes);
  }
}

export function compressRawDeflate(data: Uint8Array): Uint8Array {
  const writer = new BitWriter();
  writer.writeBits(1, 1); // BFINAL = 1
  writer.writeBits(1, 2); // BTYPE = 1 (Fixed Huffman)

  const head = new Int32Array(32768).fill(-1);
  let pos = 0;
  const n = data.length;

  while (pos < n) {
    let bestLen = 0;
    let bestDist = 0;
    if (pos + 3 <= n) {
      const h =
        ((data[pos]! << 10) ^ (data[pos + 1]! << 5) ^ data[pos + 2]!) & 0x7fff;
      const prev = head[h]!;
      head[h] = pos;
      if (prev >= 0 && pos - prev <= 32768) {
        let len = 0;
        const maxLen = Math.min(258, n - pos);
        while (len < maxLen && data[prev + len] === data[pos + len]) {
          len++;
        }
        if (len >= 3) {
          bestLen = len;
          bestDist = pos - prev;
        }
      }
    }

    if (bestLen >= 3) {
      // Find length code
      let lIdx = 0;
      for (let i = LEN_BASE.length - 1; i >= 0; i--) {
        if (bestLen >= LEN_BASE[i]!) {
          lIdx = i;
          break;
        }
      }
      const lSym = 257 + lIdx;
      writer.writeBits(FIXED_LIT_CODES[lSym]!, FIXED_LIT_BITS[lSym]!);
      if (LEN_EXTRA[lIdx]! > 0) {
        writer.writeBits(bestLen - LEN_BASE[lIdx]!, LEN_EXTRA[lIdx]!);
      }
      // Find distance code
      let dIdx = 0;
      for (let i = DIST_BASE.length - 1; i >= 0; i--) {
        if (bestDist >= DIST_BASE[i]!) {
          dIdx = i;
          break;
        }
      }
      writer.writeBits(reverseBits(dIdx, 5), 5);
      if (DIST_EXTRA[dIdx]! > 0) {
        writer.writeBits(bestDist - DIST_BASE[dIdx]!, DIST_EXTRA[dIdx]!);
      }
      // Update hash for skipped positions
      for (let s = 1; s < bestLen && pos + s + 3 <= n; s++) {
        const p = pos + s;
        const hh =
          ((data[p]! << 10) ^ (data[p + 1]! << 5) ^ data[p + 2]!) & 0x7fff;
        head[hh] = p;
      }
      pos += bestLen;
    } else {
      const lit = data[pos]!;
      writer.writeBits(FIXED_LIT_CODES[lit]!, FIXED_LIT_BITS[lit]!);
      pos++;
    }
  }

  writer.writeBits(FIXED_LIT_CODES[256]!, FIXED_LIT_BITS[256]!); // End of block
  return writer.finish();
}
