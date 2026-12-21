#!/usr/bin/env node
/**
 * JSON-lines CLI for node.preset transfer mesh (mixed-runtime interop).
 */

import * as fs from 'node:fs';
import * as readline from 'node:readline';

import { IMPL, type JsonValue } from './index.ts';
import { start as presetStart } from './preset.ts';

const MAX_STDIN_LINE = 1_048_576;

function emit(event: Record<string, unknown>): void {
  process.stdout.write(`${JSON.stringify(event)}\n`);
}

const configPath = process.argv[2];
if (configPath === undefined || configPath.length === 0) {
  emit({ event: 'error', message: 'usage: presetNode CONFIG.json' });
  process.exit(2);
}
const config = JSON.parse(fs.readFileSync(configPath, 'utf8')) as JsonValue;
const handle = await presetStart(config);
emit({
  event: 'ready',
  addr: handle.listenAddr,
  impl: IMPL,
  protocol: 'transfer',
});

const rl = readline.createInterface({ input: process.stdin });
for await (const line of rl) {
  if (line.length > MAX_STDIN_LINE) {
    emit({ event: 'error', message: 'line too long' });
    continue;
  }
  if (!line.trim()) continue;
  const cmd = JSON.parse(line) as Record<string, JsonValue>;
  const name = cmd['cmd'];
  if (name === 'connect') {
    const addr = cmd['addr'] as string;
    await handle.connect(addr);
    emit({ event: 'connected', addr });
  } else if (name === 'submit') {
    const tx = cmd['tx'] ?? cmd['message'];
    const ok = handle.submit(tx as JsonValue);
    emit({ event: 'submitted', ok });
  } else if (name === 'produce') {
    const timeVal = Number(cmd['time']);
    const producer = cmd['producer'] as string | undefined;
    const block = handle.produce(timeVal, producer);
    emit({ event: 'produced', block: block ?? null });
  } else if (name === 'state') {
    emit({ event: 'state', state: handle.state() });
  } else if (name === 'quit') {
    break;
  } else {
    emit({ event: 'error', message: `unknown cmd ${String(name)}` });
  }
}
handle.close();