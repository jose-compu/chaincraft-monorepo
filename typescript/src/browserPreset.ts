/** Browser preset — SPEC/features/browser-preset.md. */

import type { JsonValue } from './canonical.ts';
import { BrowserMesh, MemoryLink } from './browserMesh.ts';
import { parseAddress } from './channel.ts';
import { Envelope } from './envelope.ts';
import { CanonicalError, ProtocolError } from './errors.ts';
import type { RelayItem } from './peer.ts';
import {
  addObjectMessage,
  buildTarget,
  isValidObject,
  type PresetObject,
} from './presetCore.ts';
import { attachPresetAutoProducer, type PresetAutoController } from './presetAuto.ts';

export interface BrowserLink {
  send(text: string): void;
  readonly pending: string[];
}

export class BrowserPresetHandle {
  readonly webrtcAddr: string;
  readonly protocol: string;
  private readonly chain: import('./chain.ts').TransferChain | undefined;
  private readonly object: PresetObject | undefined;
  private readonly mesh: BrowserMesh;
  private readonly links = new Map<string, MemoryLink>();
  private readonly applied = new Set<string>();
  private readonly appType: string;
  private readonly config: Record<string, JsonValue>;
  private auto: (PresetAutoController & { ctx: import('./presetAuto.ts').PresetAutoContext }) | undefined;

  constructor(
    webrtcAddr: string,
    protocol: string,
    chain: import('./chain.ts').TransferChain | undefined,
    object: PresetObject | undefined,
    config: Record<string, JsonValue>,
  ) {
    this.webrtcAddr = webrtcAddr;
    this.protocol = protocol;
    this.chain = chain;
    this.object = object;
    this.config = config;
    this.mesh = new BrowserMesh();
    this.mesh.join(webrtcAddr);
    this.appType = `app.${protocol}`;
    const actions: import('./presetAuto.ts').PresetAutoActions = {
      state: () => this.state(),
      submit: (message) => this.submit(message),
    };
    if (this.chain !== undefined) {
      actions.produce = (time, producer) => this.produce(time, producer);
    }
    this.auto = attachPresetAutoProducer(config, actions);
  }

  joinPeer(addr: string): boolean {
    const parsed = parseAddress(addr);
    if (!parsed.ok) return false;
    return this.mesh.join(parsed.canonical);
  }

  state(): JsonValue {
    if (this.chain !== undefined) return this.chain.state();
    if (this.object !== undefined && 'state' in this.object) {
      return (this.object as { state(): JsonValue }).state();
    }
    return {};
  }

  private broadcast(envJson: string): void {
    for (const link of this.links.values()) link.send(envJson);
  }

  submit(message: JsonValue): boolean {
    let env: Envelope;
    try {
      env = Envelope.build(this.appType, message, { ts: 0 });
    } catch (error) {
      if (error instanceof ProtocolError) return false;
      throw error;
    }
    if (this.protocol === 'transfer') {
      const chain = this.chain;
      if (chain === undefined) return false;
      const obj =
        message !== null && typeof message === 'object' && !Array.isArray(message)
          ? (message as Record<string, JsonValue>)
          : undefined;
      if (obj !== undefined && obj['chain'] === 'transfer') {
        if (!chain.acceptBlock(message)) return false;
      } else if (!chain.submit(message)) {
        return false;
      }
    } else {
      const object = this.object;
      if (object === undefined || !isValidObject(object, message)) return false;
      addObjectMessage(object, message);
    }
    this.broadcast(env.toJson());
    return true;
  }

  produce(time: number, producer?: string): JsonValue | undefined {
    const chain = this.chain;
    if (chain === undefined) throw new Error('not a transfer node');
    const prod = producer ?? 'alice';
    const block = chain.produce(time, prod);
    if (block !== undefined) {
      const env = Envelope.build('app.transfer', block, { ts: 0 });
      this.broadcast(env.toJson());
    }
    return block;
  }

  attach(addr: string, link: MemoryLink): boolean {
    const parsed = parseAddress(addr);
    if (!parsed.ok) return false;
    if (!this.mesh.attach(parsed.canonical, link)) return false;
    this.links.set(parsed.canonical, link);
    return true;
  }

  deliver(fromAddr: string, text: string): boolean {
    const parsed = parseAddress(fromAddr);
    if (!parsed.ok) return false;
    try {
      const env = Envelope.parse(text, { nowMs: 0 });
      if (!this.applied.has(env.id) && env.type === this.appType) {
        this.applyApp(env.data);
        this.applied.add(env.id);
      }
    } catch (error) {
      if (error instanceof ProtocolError || error instanceof CanonicalError) return false;
      throw error;
    }
    return this.mesh.deliver(fromAddr, text);
  }

  private applyApp(data: JsonValue): void {
    if (this.protocol === 'transfer') {
      const chain = this.chain;
      if (chain === undefined) return;
      const obj =
        data !== null && typeof data === 'object' && !Array.isArray(data)
          ? (data as Record<string, JsonValue>)
          : undefined;
      if (obj === undefined) return;
      if (obj['chain'] === 'transfer') chain.acceptBlock(data);
      else if (obj['signature'] !== undefined) chain.submit(data);
    } else {
      const object = this.object;
      if (object !== undefined && isValidObject(object, data)) addObjectMessage(object, data);
    }
  }

  take(addr: string): RelayItem[] {
    return this.mesh.take(addr);
  }

  ready(impl: string): Record<string, string> {
    return {
      event: 'ready',
      webrtc: this.webrtcAddr,
      protocol: this.protocol,
      impl,
    };
  }

  pauseAutoProduce(): void {
    this.auto?.pauseAutoProduce();
  }

  resumeAutoProduce(): void {
    this.auto?.resumeAutoProduce();
  }

  isAutoProducePaused(): boolean {
    return this.auto?.isAutoProducePaused() ?? true;
  }

  setBlockTimeMs(ms: number): void {
    if (this.auto === undefined) {
      const actions: import('./presetAuto.ts').PresetAutoActions = {
        state: () => this.state(),
        submit: (message) => this.submit(message),
      };
      if (this.chain !== undefined) {
        actions.produce = (time, producer) => this.produce(time, producer);
      }
      this.auto = attachPresetAutoProducer(this.config, actions);
    }
    this.auto.setBlockTimeMs(ms);
  }

  blockTimeMs(): number | undefined {
    return this.auto?.blockTimeMs();
  }

  close(): void {
    this.auto?.stopAutoProduce();
    this.auto = undefined;
    this.links.clear();
  }
}

function validateWebrtcPeers(peers: JsonValue): void {
  if (!Array.isArray(peers)) throw new Error('peers must be a list');
  for (const addr of peers) {
    if (typeof addr !== 'string' || addr.length === 0) throw new Error('invalid peer address');
    const parsed = parseAddress(addr);
    if (!parsed.ok || parsed.scheme !== 'webrtc') throw new Error('peers must be webrtc addresses');
  }
}

export function startBrowser(config: JsonValue): BrowserPresetHandle {
  const map =
    config !== null && typeof config === 'object' && !Array.isArray(config)
      ? (config as Record<string, JsonValue>)
      : undefined;
  if (map === undefined) throw new Error('config must be an object');
  if ('listen' in map) throw new Error('unknown config key: listen');
  if ('udp' in map) throw new Error('unknown config key: udp');
  const webrtc = map['webrtc'];
  if (typeof webrtc !== 'string' || webrtc.length === 0) throw new Error('webrtc required');
  const local = parseAddress(webrtc);
  if (!local.ok || local.scheme !== 'webrtc') throw new Error('invalid webrtc address');
  validateWebrtcPeers(map['peers'] ?? []);
  const { protocol, chain, object } = buildTarget(map, false);
  const handle = new BrowserPresetHandle(local.canonical, protocol, chain, object, map);
  const peers = map['peers'];
  if (Array.isArray(peers)) {
    for (const addr of peers) {
      if (typeof addr === 'string' && addr.length > 0) handle.joinPeer(addr);
    }
  }
  return handle;
}