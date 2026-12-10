#!/usr/bin/env node
/** Chat mesh client — ChatGroup on top of the Level 0 mesh. */

import * as readline from 'node:readline';

import * as box from './box.ts';
import { ChatGroup, WIRE_TYPE } from './chat.ts';
import { canonicalBytes, type JsonValue } from './canonical.ts';
import { IMPL } from './features.ts';
import { ProtocolError } from './errors.ts';
import { Mesh, parseListen } from './mesh.ts';

const MAX_STDIN_LINE = 1_048_576;

function emit(event: Record<string, unknown>): void {
  process.stdout.write(`${JSON.stringify(event)}\n`);
}

const mesh = new Mesh(IMPL, emit);
const group = new ChatGroup();
mesh.onApp = (typeName, data) => {
  if (typeName === WIRE_TYPE && group.isValid(data)) {
    group.receive(data);
  }
};
const listen = parseListen(process.argv[2]);
await mesh.start(listen.host, listen.port);
emit({ event: 'ready', addr: mesh.listenAddr, impl: IMPL });

function chatAad(author: string, groupName: string, seq: number): Uint8Array {
  return canonicalBytes({
    app: 'chat',
    author,
    group: groupName,
    op: 'post',
    seq,
  });
}

function handleChat(cmd: Record<string, unknown>): Record<string, unknown> | undefined {
  const name = cmd['cmd'];
  let message: JsonValue;
  if (name === 'join') {
    message = {
      app: 'chat',
      op: 'join',
      group: cmd['group'] as string,
      author: cmd['author'] as string,
      ...(cmd['pk'] !== undefined ? { pk: cmd['pk'] as string } : {}),
    };
  } else if (name === 'leave') {
    message = {
      app: 'chat',
      op: 'leave',
      group: cmd['group'] as string,
      author: cmd['author'] as string,
    };
  } else if (name === 'post') {
    const author = cmd['author'] as string;
    const groupName = cmd['group'] as string;
    const seq = cmd['seq'] as number;
    if (cmd['to'] !== undefined && cmd['sk'] !== undefined && cmd['nonce'] !== undefined) {
      const sealed = box.seal(
        new TextEncoder().encode(cmd['text'] as string),
        Uint8Array.from(Buffer.from(cmd['nonce'] as string, 'hex')),
        Uint8Array.from(Buffer.from(cmd['to'] as string, 'hex')),
        Uint8Array.from(Buffer.from(cmd['sk'] as string, 'hex')),
        chatAad(author, groupName, seq),
      );
      message = {
        app: 'chat',
        op: 'post',
        group: groupName,
        author,
        seq,
        box: Buffer.from(sealed).toString('hex'),
      };
    } else {
      message = {
        app: 'chat',
        op: 'post',
        group: groupName,
        author,
        text: cmd['text'] as string,
        seq,
      };
    }
  } else if (name === 'open') {
    const author = cmd['author'] as string;
    const groupName = cmd['group'] as string;
    const seq = cmd['seq'] as number;
    const plain = box.openBox(
      Uint8Array.from(Buffer.from(cmd['box'] as string, 'hex')),
      Uint8Array.from(Buffer.from(cmd['pk'] as string, 'hex')),
      Uint8Array.from(Buffer.from(cmd['sk'] as string, 'hex')),
      chatAad(author, groupName, seq),
    );
    if (plain === null) return { event: 'chat.open_failed' };
    return { event: 'chat.opened', text: new TextDecoder().decode(plain) };
  } else if (name === 'state') {
    return { event: 'chat.state', state: group.state() };
  } else {
    return undefined;
  }
  if (!group.isValid(message)) throw new Error('invalid chat message');
  group.receive(message);
  const id = mesh.broadcast(WIRE_TYPE, message);
  return { event: 'chat.sent', id };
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
    const chatEvent = handleChat(cmd);
    if (chatEvent !== undefined) {
      emit(chatEvent);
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