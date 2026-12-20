#!/usr/bin/env node
/**
 * Optional live Playground smoke (CHAINCRAFT_PLAYGROUND_LIVE=1).
 * Requires Playwright browsers (cd typescript && npx playwright install chromium).
 */

import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const requireFromTypescript = createRequire(
  join(dirname(fileURLToPath(import.meta.url)), '../typescript/package.json'),
);
const { chromium } = requireFromTypescript('playwright');

const PLAYGROUND_URL =
  process.env.CHAINCRAFT_PLAYGROUND_URL?.replace(/\/$/, '') ??
  'https://chaincraft.network/playground.html';

const BALANCE_EXAMPLES = new Set([
  'live-transfer-poa',
  'live-transfer-pow',
  'live-balance',
  'live-utxo',
]);

/** Examples requested for smoke coverage; missing on the page are skipped. */
const REQUESTED_LIVE_EXAMPLES = [
  'live-peer-envelope',
  'live-pow',
  'live-poa',
  'live-pbft',
  'live-tendermint',
  'live-hotstuff',
  'live-poet',
  'live-beacon',
  'live-pox',
  'live-ouroboros',
  'live-transfer-poa',
  'live-transfer-pow',
  'live-balance',
  'live-utxo',
  'live-crdt',
  'live-pubsub',
];

const PRESET_BLOCK_RE = /state:|received |produced|block|height|slot/i;

async function launchBrowser() {
  const attempts = [{ channel: 'chrome' }, { channel: 'chromium' }, {}];
  let lastErr;
  for (const opts of attempts) {
    try {
      return await chromium.launch({ headless: true, ...opts });
    } catch (err) {
      lastErr = err;
    }
  }
  throw lastErr ?? new Error('could not launch Chromium or Chrome');
}

function playgroundUrl(exampleId, extraParams = {}) {
  const u = new URL(PLAYGROUND_URL);
  u.searchParams.set('example', exampleId);
  for (const [k, v] of Object.entries(extraParams)) {
    if (v != null && v !== '') u.searchParams.set(k, String(v));
  }
  return u.toString();
}

function trackPage(page, errors) {
  page.on('pageerror', (err) => errors.push(`pageerror: ${err?.message ?? err}`));
  page.on('console', (msg) => {
    if (msg.type() === 'error') errors.push(`console.error: ${msg.text()}`);
  });
}

function trackSignaling(page, signals) {
  page.on('websocket', (ws) => {
    const url = ws.url();
    if (!url.includes('dechess-org-peerjs') && !url.includes('/peerjs')) return;
    ws.on('framereceived', (frame) => {
      const text = frame.payload?.toString?.() ?? '';
      const type = (() => {
        try {
          return JSON.parse(text)?.type;
        } catch {
          return undefined;
        }
      })();
      if (type === 'OFFER' || type === 'ANSWER' || type === 'OPEN') {
        signals.push({ page: page.url(), type, text });
      }
    });
  });
}

async function waitForHostReady(page, timeoutMs = 90_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const state = await page.evaluate(() => {
      const out = document.getElementById('demo-output');
      if (!out) return { kind: 'wait' };
      const text = out.textContent ?? '';
      if (out.classList.contains('demo-output-error')) {
        return { kind: 'error', text };
      }
      if (/mutually exclusive|unknown preset|timed out registering/i.test(text)) {
        return { kind: 'error', text };
      }
      if (/host ready webrtc:/i.test(text)) return { kind: 'ready' };
      return { kind: 'wait' };
    });
    if (state.kind === 'ready') return;
    if (state.kind === 'error') {
      throw new Error(`host failed: ${state.text}`);
    }
    await page.waitForTimeout(500);
  }
  const text = await page.locator('#demo-output').innerText().catch(() => '');
  throw new Error(`host ready timeout; console:\n${text.slice(-2000)}`);
}

async function hostSmokeExample(browser, exampleId) {
  const errors = [];
  const signals = [];
  const context = await browser.newContext();
  const page = await context.newPage();
  trackPage(page, errors);
  trackSignaling(page, signals);

  try {
  const url = playgroundUrl(exampleId);
  await page.goto(url, { waitUntil: 'networkidle', timeout: 180_000 });
  await page.waitForFunction(
    () => (document.getElementById('demo-code')?.value?.length ?? 0) > 20,
    undefined,
    { timeout: 60_000 },
  );
  await page.waitForFunction(
    () => Array.isArray(window.__PG_EXAMPLES) && window.__PG_EXAMPLES.length > 0,
    undefined,
    { timeout: 60_000 },
  );

  const found = await page.evaluate(
    (id) => (window.__PG_EXAMPLES ?? []).includes(id),
    exampleId,
  );

  if (!found) {
    await context.close();
    return { exampleId, status: 'skip', reason: 'not on playground', errors, signals };
  }

  await page.evaluate(() => {
    const ta = document.getElementById('demo-code');
    if (ta && ta.value.length > 0 && !ta.value.endsWith('\n')) {
      ta.value += '\n';
    }
  });

  await page.click('#pg-run');
  await waitForHostReady(page);

  const statusEl = page.locator('#pg-connection-status');
  await statusEl.waitFor({ state: 'visible', timeout: 30_000 });
  const statusClass = await statusEl.getAttribute('class');
  const statusText = await statusEl.textContent();
  if (!statusClass?.includes('is-connected') || !/host ready/i.test(statusText ?? '')) {
    errors.push(`connection status: class=${statusClass} text=${statusText}`);
  }

  const presetWrap = page.locator('#pg-blocktime-wrap');
  const blocktimeVisible = await presetWrap.isVisible().catch(() => false);
  if (blocktimeVisible) {
    const outBefore = await page.locator('#demo-output').innerText();
    await page.waitForTimeout(3500);
    const outAfter = await page.locator('#demo-output').innerText();
    const grew = outAfter.length > outBefore.length;
    const matchedBlock = PRESET_BLOCK_RE.test(outAfter);
    const toggle = page.locator('#pg-blocktime-toggle');
    await toggle.waitFor({ state: 'visible', timeout: 15_000 });
    const labelBefore = await toggle.innerText();
    await toggle.click();
    const labelAfter = await toggle.innerText();
    const toggleOk =
      (labelBefore === 'Pause' && labelAfter === 'Resume') ||
      (labelBefore === 'Resume' && labelAfter === 'Pause');
    if (!grew && !matchedBlock && !toggleOk) {
      errors.push('preset: no console growth, block-like output, or Pause/Resume toggle');
    }
  }

  if (BALANCE_EXAMPLES.has(exampleId)) {
    const panel = page.locator('#pg-balances-panel');
    await panel.waitFor({ state: 'visible', timeout: 30_000 });
    const hidden = await panel.getAttribute('hidden');
    if (hidden != null) errors.push('balances panel still hidden');
    const rows = await page.locator('#pg-balances-list .pg-balance-row').count();
    if (rows < 1) errors.push('balances panel has no rows');
  }

  const hostPeerId = await page.evaluate(() => window.__hostPeerId ?? '');
  await context.close();

  return {
    exampleId,
    status: errors.length === 0 ? 'ok' : 'fail',
    errors,
    signals,
    hostPeerId,
  };
  } catch (err) {
    await context.close().catch(() => {});
    errors.push(String(err?.message ?? err));
    return { exampleId, status: 'fail', errors, signals, hostPeerId: '' };
  }
}

async function twoTabSignalingSmoke(browser, hostPeerId) {
  const errors = [];
  const signals = [];
  const hostCtx = await browser.newContext();
  const hostPage = await hostCtx.newPage();
  trackPage(hostPage, errors);
  trackSignaling(hostPage, signals);

  await hostPage.goto(playgroundUrl('live-pow'), {
    waitUntil: 'domcontentloaded',
    timeout: 120_000,
  });
  await hostPage.evaluate(() => {
    const ta = document.getElementById('demo-code');
    if (ta && ta.value.length > 0 && !ta.value.endsWith('\n')) {
      ta.value += '\n';
    }
  });
  await hostPage.click('#pg-run');
  await waitForHostReady(hostPage);
  const peerId =
    (await hostPage.evaluate(() => window.__hostPeerId ?? '')) || hostPeerId;
  if (!peerId) errors.push('missing host peer id for guest tab');

  const guestCtx = await browser.newContext();
  const guestPage = await guestCtx.newPage();
  trackPage(guestPage, errors);
  trackSignaling(guestPage, signals);

  await guestPage.goto(playgroundUrl('live-pow', { peer: peerId }), {
    waitUntil: 'domcontentloaded',
    timeout: 120_000,
  });

  await guestPage.waitForFunction(
    () => {
      const out = document.getElementById('demo-output');
      return out && /Dialing host/i.test(out.textContent ?? '');
    },
    undefined,
    { timeout: 90_000 },
  );

  await guestPage.waitForTimeout(8000);

  const guestOut = await guestPage.locator('#demo-output').innerText();
  const webrtcBlocked =
    /timed out|Could not reach host|connection closed|ICE/i.test(guestOut) &&
    !/Connected to host/i.test(guestOut);

  const offer = signals.some((s) => s.type === 'OFFER');
  const answer = signals.some((s) => s.type === 'ANSWER');
  if (!offer) errors.push('no OFFER seen on PeerJS signaling WebSocket');
  if (!answer) errors.push('no ANSWER seen on PeerJS signaling WebSocket');

  await guestCtx.close();
  await hostCtx.close();

  return {
    exampleId: 'live-pow-two-tab',
    status: errors.length === 0 ? 'ok' : 'fail',
    errors,
    signals: signals.map((s) => ({ type: s.type })),
    webrtcBlocked: webrtcBlocked ? 'noted: WebRTC data channel may be blocked in headless' : null,
  };
}

async function main() {
  if (process.env.CHAINCRAFT_PLAYGROUND_LIVE !== '1') {
    console.log('CHAINCRAFT_PLAYGROUND_LIVE is not 1; skipping playground live smoke.');
    process.exit(0);
  }

  const browser = await launchBrowser();
  const results = [];
  let hostPeerIdForGuest = '';

  try {
    const available = await browser.newPage().then(async (p) => {
      await p.goto(PLAYGROUND_URL, { waitUntil: 'domcontentloaded', timeout: 120_000 });
      const ids = await p.evaluate(() => window.__PG_EXAMPLES ?? []);
      await p.close();
      return ids;
    });

    for (const exampleId of REQUESTED_LIVE_EXAMPLES) {
      if (!available.includes(exampleId)) {
        console.log(`SKIP ${exampleId} (not listed on playground)`);
        results.push({ exampleId, status: 'skip' });
        continue;
      }
      process.stdout.write(`HOST ${exampleId} ... `);
      await new Promise((r) => setTimeout(r, 1500));
      const r = await hostSmokeExample(browser, exampleId);
      results.push(r);
      console.log(r.status);
      if (r.errors?.length) console.log(r.errors.join('\n'));
      if (r.hostPeerId && !hostPeerIdForGuest) hostPeerIdForGuest = r.hostPeerId;
    }

    process.stdout.write('TWO-TAB live-pow signaling ... ');
    const two = await twoTabSignalingSmoke(browser, hostPeerIdForGuest);
    results.push(two);
    console.log(two.status);
    if (two.webrtcBlocked) console.log(two.webrtcBlocked);
    if (two.errors?.length) console.log(two.errors.join('\n'));
  } finally {
    await browser.close();
  }

  const failed = results.filter((r) => r.status === 'fail');
  console.log(JSON.stringify({ playground: PLAYGROUND_URL, results }, null, 2));
  process.exit(failed.length === 0 ? 0 : 1);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});