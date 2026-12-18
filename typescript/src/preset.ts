/** Node preset — SPEC/features/node-preset.md. */

import type { JsonValue } from './canonical.ts';
import { Mesh, parseListen } from './mesh.ts';
import { buildTarget, jsonBool, type PresetObject } from './presetCore.ts';
import { attachPresetAutoProducer, type PresetAutoController } from './presetAuto.ts';

export class PresetHandle {
  readonly listenAddr: string;
  private readonly chain: import('./chain.ts').TransferChain | undefined;
  private readonly object: PresetObject | undefined;
  readonly protocol: string;
  private readonly mesh: Mesh;
  private auto: PresetAutoController | undefined;

  constructor(
    listenAddr: string,
    protocol: string,
    mesh: Mesh,
    config: Record<string, JsonValue>,
    chain?: import('./chain.ts').TransferChain,
    object?: PresetObject,
  ) {
    this.listenAddr = listenAddr;
    this.protocol = protocol;
    this.mesh = mesh;
    this.chain = chain;
    this.object = object;
    const actions: import('./presetAuto.ts').PresetAutoActions = {
      state: () => this.state(),
      submit: (message) => this.submit(message),
    };
    if (chain !== undefined) {
      actions.produce = (time, producer) => this.produce(time, producer);
    }
    this.auto = attachPresetAutoProducer(config, actions);
  }

  state(): JsonValue {
    if (this.chain !== undefined) return this.chain.state();
    if (this.object !== undefined && 'state' in this.object) {
      return (this.object as { state(): JsonValue }).state();
    }
    return {};
  }

  submit(message: JsonValue): boolean {
    if (this.protocol === 'transfer') {
      const chain = this.chain;
      if (chain === undefined) return false;
      const obj =
        message !== null && typeof message === 'object' && !Array.isArray(message)
          ? (message as Record<string, JsonValue>)
          : undefined;
      if (obj !== undefined && obj['chain'] === 'transfer') {
        if (chain.acceptBlock(message)) {
          this.mesh.broadcast('app.transfer', message);
          return true;
        }
        return false;
      }
      if (chain.submit(message)) {
        this.mesh.broadcast('app.transfer', message);
        return true;
      }
      return false;
    }
    const object = this.object;
    if (object === undefined) return false;
    if (!object.isValid(message)) return false;
    object.addMessage(message);
    this.mesh.broadcast(`app.${this.protocol}`, message);
    return true;
  }

  produce(time: number, producer?: string): JsonValue | undefined {
    const chain = this.chain;
    if (chain === undefined) throw new Error('not a transfer node');
    const prod = producer ?? 'alice';
    const block = chain.produce(time, prod);
    if (block !== undefined) this.mesh.broadcast('app.transfer', block);
    return block;
  }

  async connect(addr: string): Promise<void> {
    await this.mesh.connect(addr);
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
    this.auto?.setBlockTimeMs(ms);
  }

  blockTimeMs(): number | undefined {
    return this.auto?.blockTimeMs();
  }

  close(): void {
    this.auto?.stopAutoProduce();
    this.auto = undefined;
    this.mesh.close();
  }
}

function meshForTransfer(
  chain: import('./chain.ts').TransferChain,
  listen: string,
  peers: JsonValue,
  udp: boolean,
): Promise<{ mesh: Mesh; listenAddr: string }> {
  const mesh = new Mesh();
  mesh.onApp = (appType, data) => {
    if (appType !== 'app.transfer') return;
    const obj =
      data !== null && typeof data === 'object' && !Array.isArray(data)
        ? (data as Record<string, JsonValue>)
        : undefined;
    if (obj === undefined) return;
    if (obj['chain'] === 'transfer') chain.acceptBlock(data);
    else if (obj['signature'] !== undefined) chain.submit(data);
  };
  const { host, port } = parseListen(listen);
  return mesh.start(host, port).then(async (listenAddr) => {
    if (udp) await mesh.bindUdp();
    if (Array.isArray(peers)) {
      for (const addr of peers) {
        if (typeof addr === 'string' && addr.length > 0) {
          await mesh.connect(addr).catch(() => undefined);
        }
      }
    }
    return { mesh, listenAddr };
  });
}

function meshForObject(
  obj: PresetObject,
  protocol: string,
  listen: string,
  peers: JsonValue,
  udp: boolean,
): Promise<{ mesh: Mesh; listenAddr: string }> {
  const mesh = new Mesh();
  const want = `app.${protocol}`;
  mesh.onApp = (appType, data) => {
    if (appType !== want) return;
    if (obj.isValid(data)) obj.addMessage(data);
  };
  const { host, port } = parseListen(listen);
  return mesh.start(host, port).then(async (listenAddr) => {
    if (udp) await mesh.bindUdp();
    if (Array.isArray(peers)) {
      for (const addr of peers) {
        if (typeof addr === 'string' && addr.length > 0) {
          await mesh.connect(addr).catch(() => undefined);
        }
      }
    }
    return { mesh, listenAddr };
  });
}

export async function start(config: JsonValue): Promise<PresetHandle> {
  const map =
    config !== null && typeof config === 'object' && !Array.isArray(config)
      ? (config as Record<string, JsonValue>)
      : undefined;
  if (map === undefined) throw new Error('config must be an object');
  const listen = typeof map['listen'] === 'string' ? map['listen'] : '127.0.0.1:0';
  const peers = map['peers'] ?? [];
  const udp = jsonBool(map['udp']) ?? false;
  const { protocol, chain, object } = buildTarget(map, true);
  if (chain !== undefined) {
    const { mesh, listenAddr } = await meshForTransfer(chain, listen, peers, udp);
    return new PresetHandle(listenAddr, protocol, mesh, map, chain);
  }
  const { mesh, listenAddr } = await meshForObject(object!, protocol, listen, peers, udp);
  return new PresetHandle(listenAddr, protocol, mesh, map, undefined, object);
}