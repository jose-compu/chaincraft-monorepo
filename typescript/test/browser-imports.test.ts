/** browser.ts import graph must not pull node: transports. */

import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '../src');

function reachable(from: string, seen: Set<string> = new Set()): Set<string> {
  if (seen.has(from)) return seen;
  seen.add(from);
  let text: string;
  try {
    text = readFileSync(join(root, from), 'utf8');
  } catch {
    return seen;
  }
  const re = /from '\.\/([^']+\.ts)'/g;
  for (const match of text.matchAll(re)) {
    reachable(match[1]!, seen);
  }
  return seen;
}

test('browser entry avoids node built-ins', () => {
  const files = reachable('browser.ts');
  for (const file of files) {
    const text = readFileSync(join(root, file), 'utf8');
    const stripped = text.replace(/\/\*[\s\S]*?\*\//g, '').replace(/\/\/.*$/gm, '');
    assert.equal(
      /\bfrom\s+['"]node:|import\s+[^'"]*['"]node:/.test(stripped),
      false,
      `${file} imports node:`,
    );
  }
  assert.ok(files.has('browserPreset.ts'));
});