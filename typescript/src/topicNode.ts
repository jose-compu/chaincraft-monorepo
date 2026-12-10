#!/usr/bin/env node
/** Topic pub/sub mesh client — TopicGroup on top of the Level 0 mesh. */

import * as readline from 'node:readline';

import * as box from './box.ts';
import { relayTargets, TopicGroup, WIRE_TYPE } from './topic.ts';
import { canonicalBytes, type JsonValue } from './canonical.ts';
import { IMPL } from './features.ts';
import { ProtocolError } from './errors.ts';
import { Mesh, parseListen } from './mesh.ts';

const MAX_STDIN_LINE = 1_048_576;

function emit(event: Record<string, unknown>): void {
  process.stdout.write(`${JSON.stringify(event)}\n`);
}

const mesh = new Mesh(IMPL, emit);
const group = new TopicGroup();
let mode = 'flood';
const peers = new Set<string>();
mesh.onApp = (typeName, data) => {
  if (typeName === WIRE_TYPE && group.isValid(data)) {
    group.receive(data);
  }
};
const listen = parseListen(process.argv[2]);
await mesh.start(listen.host, listen.port);
emit({ event: 'ready', addr: mesh.listenAddr, impl: IMPL });

function topicAad(peer: string, topic: string, seq: number): Uint8Array {
  return canonicalBytes({
    app: 'topic',
    op: 'publish',
    peer,
    seq,
    topic,
  });
}

function handleTopic(cmd: Record<string, unknown>): Record<string, unknown> | undefined {
  const name = cmd['cmd'];
  if (name === 'mode') {
    const value = cmd['mode'];
    if (value !== 'flood' && value !== 'scoped') throw new Error('mode must be flood or scoped');
    mode = value;
    return { event: 'topic.mode', mode };
  }
  if (name === 'peer_add') {
    const peer = cmd['peer'] as string;
    peers.add(peer);
    return { event: 'topic.peer', peer };
  }
  if (name === 'relay') {
    const topic = cmd['topic'] as string;
    const peerList = Array.isArray(cmd['peers'])
      ? (cmd['peers'] as string[])
      : Array.from(peers);
    const targets = relayTargets(mode, topic, group.subscriberMap(), peerList);
    return { event: 'topic.relay', targets };
  }
  let message: JsonValue;
  if (name === 'subscribe') {
    message = {
      app: 'topic',
      op: 'subscribe',
      topic: cmd['topic'] as string,
      peer: cmd['peer'] as string,
      ...(cmd['pk'] !== undefined ? { pk: cmd['pk'] as string } : {}),
    };
  } else if (name === 'unsubscribe') {
    message = {
      app: 'topic',
      op: 'unsubscribe',
      topic: cmd['topic'] as string,
      peer: cmd['peer'] as string,
    };
  } else if (name === 'publish') {
    const peer = cmd['peer'] as string;
    const topic = cmd['topic'] as string;
    const seq = cmd['seq'] as number;
    if (cmd['to'] !== undefined && cmd['sk'] !== undefined && cmd['nonce'] !== undefined) {
      const sealed = box.seal(
        new TextEncoder().encode(cmd['text'] as string),
        Uint8Array.from(Buffer.from(cmd['nonce'] as string, 'hex')),
        Uint8Array.from(Buffer.from(cmd['to'] as string, 'hex')),
        Uint8Array.from(Buffer.from(cmd['sk'] as string, 'hex')),
        topicAad(peer, topic, seq),
      );
      message = {
        app: 'topic',
        op: 'publish',
        topic,
        peer,
        seq,
        box: Buffer.from(sealed).toString('hex'),
      };
    } else {
      message = {
        app: 'topic',
        op: 'publish',
        topic,
        peer,
        text: cmd['text'] as string,
        seq,
      };
    }
  } else if (name === 'open') {
    const peer = cmd['peer'] as string;
    const topic = cmd['topic'] as string;
    const seq = cmd['seq'] as number;
    const plain = box.openBox(
      Uint8Array.from(Buffer.from(cmd['box'] as string, 'hex')),
      Uint8Array.from(Buffer.from(cmd['pk'] as string, 'hex')),
      Uint8Array.from(Buffer.from(cmd['sk'] as string, 'hex')),
      topicAad(peer, topic, seq),
    );
    if (plain === null) return { event: 'topic.open_failed' };
    return { event: 'topic.opened', text: new TextDecoder().decode(plain) };
  } else if (name === 'state') {
    return { event: 'topic.state', state: group.state() };
  } else {
    return undefined;
  }
  if (!group.isValid(message)) throw new Error('invalid topic message');
  group.receive(message);
  const id = mesh.broadcast(WIRE_TYPE, message);
  return { event: 'topic.sent', id };
}

const rl = readline.createInterface({ input: process.stdin });
for await (const line of rl) {
  if (line.length > MAX_STDIN_LINE) {
    emit({ event: 'error', message: 'line too long' });
    continue;
  }
  if (!line.trim()) continue;
  const cmd = JSON.parse(line) as Record<string, unknown>;
  try {
    const topicEvent = handleTopic(cmd);
    if (topicEvent !== undefined) {
      emit(topicEvent);
    } else if (cmd['cmd'] === 'connect') {
      await mesh.connect(cmd['addr'] as string);
      emit({ event: 'connected', addr: cmd['addr'] });
    } else if (cmd['cmd'] === 'send') {
      const id = mesh.broadcast(cmd['type'] as string, cmd['data'] as JsonValue);
      emit({ event: 'sent', id });
    } else if (cmd['cmd'] === 'ids') {
      emit({ event: 'ids', ids: mesh.ids() });
    } else if (cmd['cmd'] === 'quit') {
      break;
    } else {
      emit({ event: 'error', message: `unknown cmd ${String(cmd['cmd'])}` });
    }
  } catch (error) {
    const message = error instanceof ProtocolError ? error.message : String(error);
    emit({ event: 'error', message });
  }
}
mesh.close();