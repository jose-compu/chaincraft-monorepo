/** The browser entry must not pull node:net or the TCP mesh. */

import assert from 'node:assert/strict';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { canonicalJson, peerOptions } from '../src/browser.ts';

const src = join(dirname(fileURLToPath(import.meta.url)), '../src');
const distBrowser = join(dirname(fileURLToPath(import.meta.url)), '../dist/browser.js');

function localImports(file: string): string[] {
  const text = readFileSync(file, 'utf8');
  const found: string[] = [];
  for (const match of text.matchAll(/from '\.\/([^']+)'/g)) {
    const name = (match[1] ?? '').replace(/\.ts$/, '');
    found.push(join(src, `${name}.ts`));
  }
  return found;
}

function walkNoNodeNet(entry: string, seen = new Set<string>()): Set<string> {
  if (seen.has(entry)) return seen;
  seen.add(entry);
  const text = readFileSync(entry, 'utf8');
  const imports = text
    .split('\n')
    .filter((line) => line.includes(' from ') || line.includes('import('))
    .join('\n');
  assert.doesNotMatch(imports, /node:/, entry);
  assert.doesNotMatch(imports, /mesh\.ts/, entry);
  assert.doesNotMatch(imports, /adapters\.ts/, entry);
  if (entry.endsWith('.ts')) {
    for (const child of localImports(entry)) {
      walkNoNodeNet(child, seen);
    }
  }
  return seen;
}

test('browser entry stays off node builtins', () => {
  const seen = walkNoNodeNet(join(src, 'browser.ts'));
  assert.ok(seen.size > 1);
  assert.equal(peerOptions().host, 'dechess-org-peerjs.vercel.app');
  assert.equal(canonicalJson({ b: 1, a: 2 }), '{"a":2,"b":1}');
});

test('compiled browser bundle stays off node builtins', () => {
  if (!existsSync(distBrowser)) return;
  walkNoNodeNet(distBrowser);
  const text = readFileSync(distBrowser, 'utf8');
  assert.doesNotMatch(text, /node:/);
  assert.match(text, /BrowserMesh/);
  assert.match(text, /canonicalJson/);
});