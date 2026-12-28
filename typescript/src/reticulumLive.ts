/** Live TCP/UDP Reticulum peer bridges and KISS framing (SPEC/features/channel-reticulum-live.md). */

import { ProtocolError } from './errors.ts';
import {
  KISS_CMD_DATA,
  KissStreamDecoder,
  isLiveSocketSupported,
  kissDecode,
  kissEncode,
} from './kiss.ts';
import { MAX_PACKET_BYTES } from './reticulum.ts';

export {
  KISS_FEND,
  KISS_FESC,
  KISS_TFEND,
  KISS_TFESC,
  KISS_CMD_DATA,
  KISS_CMD_TXDELAY,
  KISS_CMD_P,
  KISS_CMD_SLOTTIME,
  KISS_CMD_TXTAIL,
  KISS_CMD_FULLDUPLEX,
  KISS_CMD_READY,
  KISS_CMD_RETURN,
  RNODE_LORA_MTU,
  isLiveSocketSupported,
  kissEncode,
  kissDecode,
  KissStreamDecoder,
  type KissFrame,
} from './kiss.ts';

export interface BridgeAddress {
  host: string;
  port: number;
}

export class TcpReticulumBridge {
  readonly mtu: number;
  private server: import('node:net').Server | null = null;
  private queue: Uint8Array[] = [];
  private waiters: Array<(payload: Uint8Array | null) => void> = [];
  address: BridgeAddress = { host: '127.0.0.1', port: 0 };

  constructor(mtu = MAX_PACKET_BYTES) {
    this.mtu = mtu;
  }

  async bind(host = '127.0.0.1', port = 0): Promise<BridgeAddress> {
    if (!isLiveSocketSupported()) {
      throw new ProtocolError(
        'live TCP sockets are unavailable in browser environments',
      );
    }
    const net = await import('node:net');
    const server = net.createServer((socket) => {
      const decoder = new KissStreamDecoder(this.mtu);
      socket.on('data', (chunk: Buffer) => {
        try {
          const frames = decoder.feed(new Uint8Array(chunk));
          for (const frame of frames) {
            const waiter = this.waiters.shift();
            if (waiter) waiter(frame.payload);
            else this.queue.push(frame.payload);
          }
        } catch {
          socket.destroy();
        }
      });
    });
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(port, host, () => resolve());
    });
    const addr = server.address();
    if (!addr || typeof addr === 'string') {
      server.close();
      throw new ProtocolError('unexpected TCP server address');
    }
    this.server = server;
    this.address = { host: addr.address, port: addr.port };
    return this.address;
  }

  async sendTo(host: string, port: number, payload: Uint8Array): Promise<void> {
    if (!isLiveSocketSupported()) {
      throw new ProtocolError(
        'live TCP sockets are unavailable in browser environments',
      );
    }
    const frame = kissEncode(payload, KISS_CMD_DATA, this.mtu);
    const net = await import('node:net');
    await new Promise<void>((resolve, reject) => {
      const socket = net.createConnection({ host, port }, () => {
        socket.end(frame, () => resolve());
      });
      socket.once('error', reject);
    });
  }

  async recv(timeoutMs = 2000): Promise<Uint8Array | null> {
    if (this.queue.length > 0) {
      return this.queue.shift() ?? null;
    }
    return new Promise<Uint8Array | null>((resolve) => {
      const timer = setTimeout(() => {
        const idx = this.waiters.indexOf(onMsg);
        if (idx >= 0) this.waiters.splice(idx, 1);
        resolve(null);
      }, timeoutMs);
      const onMsg = (payload: Uint8Array | null) => {
        clearTimeout(timer);
        resolve(payload);
      };
      this.waiters.push(onMsg);
    });
  }

  async close(): Promise<void> {
    const s = this.server;
    this.server = null;
    if (!s) return;
    await new Promise<void>((resolve) => s.close(() => resolve()));
  }
}

export class UdpReticulumBridge {
  readonly mtu: number;
  private socket: import('node:dgram').Socket | null = null;
  private queue: Array<{ payload: Uint8Array; from: BridgeAddress }> = [];
  private waiters: Array<
    (item: { payload: Uint8Array; from: BridgeAddress } | null) => void
  > = [];
  address: BridgeAddress = { host: '127.0.0.1', port: 0 };

  constructor(mtu = MAX_PACKET_BYTES) {
    this.mtu = mtu;
  }

  async bind(host = '127.0.0.1', port = 0): Promise<BridgeAddress> {
    if (!isLiveSocketSupported()) {
      throw new ProtocolError(
        'live UDP sockets are unavailable in browser environments',
      );
    }
    const dgram = await import('node:dgram');
    const socket = dgram.createSocket('udp4');
    socket.on('message', (msg: Buffer, rinfo) => {
      try {
        const decoded = kissDecode(new Uint8Array(msg), this.mtu);
        const item = {
          payload: decoded.payload,
          from: { host: rinfo.address, port: rinfo.port },
        };
        const waiter = this.waiters.shift();
        if (waiter) waiter(item);
        else this.queue.push(item);
      } catch {
        // drop malformed datagram
      }
    });
    await new Promise<void>((resolve, reject) => {
      socket.once('error', reject);
      socket.bind(port, host, () => resolve());
    });
    const addr = socket.address();
    this.socket = socket;
    this.address = { host: addr.address, port: addr.port };
    return this.address;
  }

  async sendTo(host: string, port: number, payload: Uint8Array): Promise<void> {
    if (!isLiveSocketSupported()) {
      throw new ProtocolError(
        'live UDP sockets are unavailable in browser environments',
      );
    }
    if (!this.socket) {
      throw new ProtocolError('UDP bridge is not bound');
    }
    const frame = kissEncode(payload, KISS_CMD_DATA, this.mtu);
    await new Promise<void>((resolve, reject) => {
      this.socket!.send(frame, port, host, (err) => {
        if (err) reject(err);
        else resolve();
      });
    });
  }

  async recv(
    timeoutMs = 2000,
  ): Promise<{ payload: Uint8Array; from: BridgeAddress } | null> {
    if (this.queue.length > 0) {
      return this.queue.shift() ?? null;
    }
    return new Promise((resolve) => {
      const timer = setTimeout(() => {
        const idx = this.waiters.indexOf(onMsg);
        if (idx >= 0) this.waiters.splice(idx, 1);
        resolve(null);
      }, timeoutMs);
      const onMsg = (
        item: { payload: Uint8Array; from: BridgeAddress } | null,
      ) => {
        clearTimeout(timer);
        resolve(item);
      };
      this.waiters.push(onMsg);
    });
  }

  async close(): Promise<void> {
    const s = this.socket;
    this.socket = null;
    if (!s) return;
    await new Promise<void>((resolve) => s.close(() => resolve()));
  }
}
