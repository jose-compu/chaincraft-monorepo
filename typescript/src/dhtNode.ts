#!/usr/bin/env node
/** DHT mesh client — DhtTable on top of the Level 0 mesh. */

import * as readline from 'node:readline';

import { DhtTable, WIRE_TYPE } from './dht.ts';
import { type JsonValue } from './canonical.ts';
import { ProtocolError } from './errors.ts';
import { IMPL } from './features.ts';
import { Mesh, parseListen } from './mesh.ts';

const MAX_STDIN_LINE = 1_048_576;

function emit(event: Record<string, unknown>): void {
  process.stdout.write(`${JSON.stringify(event)}\n`);
}

const selfId = process.argv[2] ?? '0'.repeat(64);
const listen = parseListen(process.argv[3]);
const mesh = new Mesh(IMPL, emit);
let table: DhtTable;
try {
  table = new DhtTable(selfId);
} catch (err) {
  const message = err instanceof ProtocolError ? err.message : String(err);
  emit({ event: 'error', message });
  process.exit(1);
}

mesh.onApp = (typeName, data) => {
  if (typeName === WIRE_TYPE && table.isValid(data)) {
    table.receive(data);
  }
};
await mesh.start(listen.host, listen.port);
emit({ event: 'ready', addr: mesh.listenAddr, impl: IMPL });

function handleDht(cmd: Record<string, unknown>): Record<string, unknown> | undefined {
  const name = cmd['cmd'];
  let message: JsonValue;
  if (name === 'state') {
    return { event: 'dht.state', state: table.state() };
  }
  if (name === 'ping') {
    message = {
      app: 'dht',
      from: selfId,
      op: 'ping',
      to: cmd['to'] as string,
    };
  } else if (name === 'store') {
    message = {
      app: 'dht',
      from: selfId,
      op: 'store',
      key: cmd['key'] as string,
      value: cmd['value'] as string,
    };
  } else if (name === 'find_node') {
    message = {
      app: 'dht',
      from: selfId,
      op: 'find_node',
      target: cmd['target'] as string,
    };
  } else if (name === 'find_value') {
    message = {
      app: 'dht',
      from: selfId,
      op: 'find_value',
      key: cmd['key'] as string,
    };
  } else {
    return undefined;
  }
  if (!table.isValid(message)) {
    throw new Error('invalid dht message');
  }
  table.receive(message);
  const id = mesh.broadcast(WIRE_TYPE, message);
  return { event: 'dht.sent', id };
}

const rl = readline.createInterface({ input: process.stdin, terminal: false });
for await (const line of rl) {
  if (line.length > MAX_STDIN_LINE) {
    emit({ event: 'error', message: 'line too long' });
    continue;
  }
  const trimmed = line.trim();
  if (trimmed.length === 0) continue;
  try {
    const cmd = JSON.parse(trimmed) as Record<string, unknown>;
    const dhtEvent = handleDht(cmd);
    if (dhtEvent !== undefined) {
      emit(dhtEvent);
      continue;
    }
    if (cmd['cmd'] === 'connect') {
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
  } catch (err) {
    emit({ event: 'error', message: String(err) });
  }
}
await mesh.close();