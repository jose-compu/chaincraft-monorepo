/** Pure browser-safe RNode KISS framing (SPEC/features/channel-reticulum-live.md). */

import { ProtocolError } from './errors.ts';

export const KISS_FEND = 0xc0;
export const KISS_FESC = 0xdb;
export const KISS_TFEND = 0xdc;
export const KISS_TFESC = 0xdd;

export const KISS_CMD_DATA = 0x00;
export const KISS_CMD_TXDELAY = 0x01;
export const KISS_CMD_P = 0x02;
export const KISS_CMD_SLOTTIME = 0x03;
export const KISS_CMD_TXTAIL = 0x04;
export const KISS_CMD_FULLDUPLEX = 0x05;
export const KISS_CMD_READY = 0x0f;
export const KISS_CMD_RETURN = 0xff;

export const RNODE_LORA_MTU = 500;

export interface KissFrame {
  cmd: number;
  payload: Uint8Array;
}

export function isLiveSocketSupported(): boolean {
  return (
    typeof process !== 'undefined' &&
    typeof process.versions === 'object' &&
    process.versions !== null &&
    typeof process.versions.node === 'string'
  );
}

export function kissEncode(
  payload: Uint8Array,
  cmd = KISS_CMD_DATA,
  mtu = RNODE_LORA_MTU,
): Uint8Array {
  if (!Number.isInteger(cmd) || cmd < 0 || cmd > 0xff) {
    throw new ProtocolError('cmd must be 0..=255');
  }
  if (!Number.isInteger(mtu) || mtu < 1) {
    throw new ProtocolError('mtu must be at least 1');
  }
  if (cmd === KISS_CMD_DATA && payload.length === 0) {
    throw new ProtocolError('KISS data frame payload cannot be empty');
  }
  if (payload.length > mtu) {
    throw new ProtocolError('KISS payload exceeds MTU');
  }
  const out: number[] = [KISS_FEND, cmd];
  for (const byte of payload) {
    if (byte === KISS_FEND) {
      out.push(KISS_FESC, KISS_TFEND);
    } else if (byte === KISS_FESC) {
      out.push(KISS_FESC, KISS_TFESC);
    } else {
      out.push(byte);
    }
  }
  out.push(KISS_FEND);
  return new Uint8Array(out);
}

export function kissDecode(frame: Uint8Array, mtu = RNODE_LORA_MTU): KissFrame {
  if (!Number.isInteger(mtu) || mtu < 1) {
    throw new ProtocolError('mtu must be at least 1');
  }
  if (
    frame.length < 3 ||
    frame[0] !== KISS_FEND ||
    frame[frame.length - 1] !== KISS_FEND
  ) {
    throw new ProtocolError('invalid KISS frame boundaries');
  }
  const cmd = frame[1]!;
  const payload: number[] = [];
  for (let i = 2; i < frame.length - 1; i++) {
    const b = frame[i]!;
    if (b === KISS_FEND) {
      throw new ProtocolError('unescaped FEND inside KISS frame');
    }
    if (b === KISS_FESC) {
      i += 1;
      if (i >= frame.length - 1) {
        throw new ProtocolError('dangling FESC in KISS frame');
      }
      const esc = frame[i];
      if (esc === KISS_TFEND) payload.push(KISS_FEND);
      else if (esc === KISS_TFESC) payload.push(KISS_FESC);
      else throw new ProtocolError('invalid KISS escape byte');
    } else {
      payload.push(b);
    }
  }
  if (cmd === KISS_CMD_DATA && payload.length === 0) {
    throw new ProtocolError('empty KISS data payload');
  }
  if (payload.length > mtu) {
    throw new ProtocolError('decoded KISS payload exceeds MTU');
  }
  return { cmd, payload: new Uint8Array(payload) };
}

export class KissStreamDecoder {
  readonly mtu: number;
  private inFrame = false;
  private buf: number[] = [];

  constructor(mtu = RNODE_LORA_MTU) {
    if (!Number.isInteger(mtu) || mtu < 1) {
      throw new ProtocolError('mtu must be at least 1');
    }
    this.mtu = mtu;
  }

  feed(chunk: Uint8Array): KissFrame[] {
    const frames: KissFrame[] = [];
    const maxEncoded = this.mtu * 2 + 4;
    for (const byte of chunk) {
      if (byte === KISS_FEND) {
        if (this.inFrame && this.buf.length > 0) {
          const raw = new Uint8Array(this.buf.length + 2);
          raw[0] = KISS_FEND;
          raw.set(this.buf, 1);
          raw[raw.length - 1] = KISS_FEND;
          this.buf = [];
          this.inFrame = false;
          frames.push(kissDecode(raw, this.mtu));
        } else {
          this.buf = [];
          this.inFrame = true;
        }
      } else if (this.inFrame) {
        this.buf.push(byte);
        if (this.buf.length > maxEncoded) {
          this.buf = [];
          this.inFrame = false;
          throw new ProtocolError(
            'KISS stream frame exceeds maximum encoded size',
          );
        }
      }
    }
    return frames;
  }
}
