#!/usr/bin/env node
/** Topic pub/sub mesh client — TopicGroup on top of the Level 0 mesh. */

import * as readline from 'node:readline';

import { relayTargets, TopicGroup, WIRE_TYPE } from './topic.ts';
import { type JsonValue } from './canonical.ts';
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
    };
  } else if (name === 'unsubscribe') {
    message = {
      app: 'topic',
      op: 'unsubscribe',
      topic: cmd['topic'] as string,
      peer: cmd['peer'] as string,
    };
  } else if (name === 'publish') {
    message = {
      app: 'topic',
      op: 'publish',
      topic: cmd['topic'] as string,
      peer: cmd['peer'] as string,
      text: cmd['text'] as string,
      seq: cmd['seq'] as number,
    };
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