#!/usr/bin/env node
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const BLOCKTIME = "400";
const MIN_CONVERGED_HEIGHT = 2;
const STATUS_TIMEOUT_MS = 25000;
const CONVERGE_POLL_MS = 400;
const CONVERGE_MAX_POLLS = 25;
const AUTO_WARMUP_MS = 4500;
const TRANSFER_WARMUP_MS = 6000;

async function servePlayground() {
  const server = createServer(async (req, res) => {
    const path = req.url?.split("?")[0] || "/";
    const file = path === "/" || path === "/playground.html" ? "playground.html" : path.replace(/^\//, "");
    try {
      const data = await readFile(join(root, file));
      const ext = file.split(".").pop();
      const types = { html: "text/html", css: "text/css", png: "image/png", js: "text/javascript" };
      res.writeHead(200, { "Content-Type": types[ext] || "application/octet-stream" });
      res.end(data);
    } catch {
      res.writeHead(404);
      res.end("not found");
    }
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const { port } = server.address();
  return { server, base: `http://127.0.0.1:${port}/playground.html` };
}

function guestUrl(base, peerId, example, preset, chainSeed, { poaSlot } = {}) {
  const u = new URL(base);
  u.searchParams.set("example", example);
  u.searchParams.set("preset", preset);
  u.searchParams.set("peer", peerId);
  u.searchParams.set("blocktime", BLOCKTIME);
  if (chainSeed) u.searchParams.set("seed", chainSeed);
  if (poaSlot != null) u.searchParams.set("poa_slot", String(poaSlot));
  return u.href;
}

async function readTransferChainMetrics(page) {
  return page.evaluate(() => {
    const out = document.getElementById("demo-output")?.textContent || "";
    const supplies = [...out.matchAll(/"total_supply":(\d+)/g)].map((m) => Number(m[1]));
    const rewards = [...out.matchAll(/"last_reward":(\d+)/g)].map((m) => Number(m[1]));
    return {
      totalSupply: supplies.length ? Math.max(...supplies) : 0,
      lastReward: rewards.length ? Math.max(...rewards) : 0,
    };
  });
}

function assertPolishOutput(snap, name, errors, { maxSyncPull = 4 } = {}) {
  if (snap.hasErrorClass) errors.push(`${name} demo-output-error class set`);
  if (snap.text.includes("Channel is closed")) {
    errors.push(`${name} output contains 'Channel is closed'`);
  }
  if (/height \?/.test(snap.text)) {
    errors.push(`${name} output contains 'height ?' placeholder`);
  }
  if (snap.text.includes("ignored invalid message")) {
    errors.push(`${name} output contains 'ignored invalid message'`);
  }
  if (/\balice\b/i.test(snap.text) || /\bbob\b/i.test(snap.text)) {
    errors.push(`${name} output contains alice/bob placeholder names`);
  }
  const syncPullLogs = snap.text.match(/sync pull: resent/g);
  if (syncPullLogs && syncPullLogs.length > maxSyncPull) {
    errors.push(`${name} excessive sync pull logs (${syncPullLogs.length})`);
  }
}

async function readCoinbase(page) {
  return page.evaluate(() => window.__playgroundTabCoinbase || "");
}

async function readBalanceMap(page) {
  return page.evaluate(() => {
    const map = {};
    for (const row of document.querySelectorAll("#pg-balances-list .pg-balance-row")) {
      const acct = row.querySelector(".pg-balance-account")?.title || "";
      const amt = Number(row.querySelector(".pg-balance-amount")?.textContent || 0);
      if (acct) map[acct] = amt;
    }
    return map;
  });
}

async function runPresetScenario(browser, base, { example, preset, label, requireConvergence }) {
  const errors = [];
  const host = await browser.newPage();
  host.on("pageerror", (e) => errors.push(`host pageerror: ${e.message}`));
  host.on("console", (msg) => {
    if (msg.type() === "error") errors.push(`host console: ${msg.text()}`);
  });

  const hostUrl = new URL(base);
  hostUrl.searchParams.set("example", example);
  hostUrl.searchParams.set("preset", preset);
  hostUrl.searchParams.set("blocktime", BLOCKTIME);
  await host.goto(hostUrl.href);
  await host.click("#pg-run");
  await host.waitForFunction(() => typeof window.__hostPeerId === "string" && window.__hostPeerId.length > 8, null, {
    timeout: STATUS_TIMEOUT_MS,
  });
  const peerId = await host.evaluate(() => window.__hostPeerId);
  const chainSeed = await host.evaluate(() => window.__playgroundChainSeed || "");
  if (!/^[0-9a-f]{64}$/.test(chainSeed)) {
    errors.push("host missing 64-hex chain seed after run");
  }
  const guest1 = await browser.newPage();
  const guest2 = await browser.newPage();
  for (const [p, name] of [[guest1, "g1"], [guest2, "g2"]]) {
    p.on("pageerror", (e) => errors.push(`${name} pageerror: ${e.message}`));
    p.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`${name} console: ${msg.text()}`);
    });
    await p.goto(guestUrl(base, peerId, example, preset, chainSeed));
  }

  const statusNeedle = "2 peers";
  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    try {
      await p.waitForFunction(
        (needle) => {
          const el = document.getElementById("pg-connection-status");
          return el && !el.hidden && el.textContent.includes(needle);
        },
        statusNeedle,
        { timeout: STATUS_TIMEOUT_MS },
      );
    } catch {
      const txt = await p.evaluate(() => document.getElementById("pg-connection-status")?.textContent || "");
      errors.push(`${name} missing '${statusNeedle}' status (got '${txt}')`);
    }
  }

  const gossipNeedle = "(gossip)";
  for (const [p, name] of [[guest1, "g1"], [guest2, "g2"]]) {
    try {
      await p.waitForFunction(
        (needle) => (document.getElementById("demo-output")?.textContent || "").includes(needle),
        gossipNeedle,
        { timeout: STATUS_TIMEOUT_MS },
      );
    } catch {
      const out = await p.evaluate(() => document.getElementById("demo-output")?.textContent || "");
      errors.push(`${name} missing gossip block log: ${out.slice(-500)}`);
    }
  }

  await host.waitForTimeout(AUTO_WARMUP_MS);

  const readHeight = async (p) =>
    p.evaluate(() => {
      const out = document.getElementById("demo-output")?.textContent || "";
      const matches = [...out.matchAll(/"height":(\d+)/g)].map((m) => Number(m[1]));
      return matches.length ? Math.max(...matches) : 0;
    });

  if (requireConvergence) {
    let heights = null;
    for (let i = 0; i < CONVERGE_MAX_POLLS; i += 1) {
      const hh = await readHeight(host);
      const h1 = await readHeight(guest1);
      const h2 = await readHeight(guest2);
      if (hh >= MIN_CONVERGED_HEIGHT && h1 >= MIN_CONVERGED_HEIGHT && h2 >= MIN_CONVERGED_HEIGHT) {
        const spread = Math.max(hh, h1, h2) - Math.min(hh, h1, h2);
        if (spread <= 2) {
          heights = { hh, h1, h2, spread };
          break;
        }
      }
      await new Promise((r) => setTimeout(r, CONVERGE_POLL_MS));
    }
    if (!heights) {
      const hh = await readHeight(host);
      const h1 = await readHeight(guest1);
      const h2 = await readHeight(guest2);
      errors.push(
        `height not converged host=${hh} g1=${h1} g2=${h2} (expected all equal and >= ${MIN_CONVERGED_HEIGHT})`,
      );
    } else {
      console.log(`  converged heights host=${heights.hh} g1=${heights.h1} g2=${heights.h2}`);
    }
  }

  for (const [p, name] of [
    [host, "host"],
    [guest1, "g1"],
    [guest2, "g2"],
  ]) {
    const snap = await p.evaluate(() => ({
      text: document.getElementById("demo-output")?.textContent || "",
      hasErrorClass: document.getElementById("demo-output")?.classList.contains("demo-output-error") ?? false,
    }));
    assertPolishOutput(snap, name, errors);
  }

  await host.close();
  await guest1.close();
  await guest2.close();

  return { label, peerId, chainSeed, errors };
}

async function runTransferPoaScenario(browser, base) {
  const errors = [];
  const host = await browser.newPage();
  const guest1 = await browser.newPage();
  const guest2 = await browser.newPage();
  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    p.on("pageerror", (e) => errors.push(`${name} pageerror: ${e.message}`));
    p.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`${name} console: ${msg.text()}`);
    });
  }

  const hostUrl = new URL(base);
  hostUrl.searchParams.set("example", "live-transfer-poa");
  hostUrl.searchParams.set("preset", "transfer-poa");
  hostUrl.searchParams.set("blocktime", BLOCKTIME);
  await host.goto(hostUrl.href);
  await host.click("#pg-run");
  await host.waitForFunction(() => typeof window.__hostPeerId === "string" && window.__hostPeerId.length > 8, null, {
    timeout: STATUS_TIMEOUT_MS,
  });
  const peerId = await host.evaluate(() => window.__hostPeerId);
  const chainSeed = await host.evaluate(() => window.__playgroundChainSeed || "");
  if (!/^[0-9a-f]{64}$/.test(chainSeed)) {
    errors.push("transfer-poa host missing chain seed");
  }

  await guest1.goto(guestUrl(base, peerId, "live-transfer-poa", "transfer-poa", chainSeed, { poaSlot: 1 }));
  await guest2.goto(guestUrl(base, peerId, "live-transfer-poa", "transfer-poa", chainSeed, { poaSlot: 2 }));

  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    try {
      await p.waitForFunction(
        () => {
          const el = document.getElementById("pg-connection-status");
          return el && !el.hidden && el.textContent.includes("2 peers");
        },
        null,
        { timeout: STATUS_TIMEOUT_MS },
      );
    } catch {
      errors.push(`${name} transfer-poa failed to reach 2-peer mesh`);
    }
  }

  await host.waitForTimeout(TRANSFER_WARMUP_MS);

  const hostPk = await readCoinbase(host);
  const g1Pk = await readCoinbase(guest1);
  const g2Pk = await readCoinbase(guest2);
  console.log(`  transfer-poa coinbases host=${hostPk.slice(0, 8)} g1=${g1Pk.slice(0, 8)} g2=${g2Pk.slice(0, 8)}`);
  if (!/^[0-9a-f]{64}$/.test(hostPk) || !/^[0-9a-f]{64}$/.test(g1Pk) || !/^[0-9a-f]{64}$/.test(g2Pk)) {
    errors.push("transfer-poa coinbase missing or not 64-hex Schnorr");
  }
  if (new Set([hostPk, g1Pk, g2Pk]).size < 3) {
    errors.push("transfer-poa expected three distinct tab coinbase addresses");
  }

  for (const [p, name] of [
    [host, "host"],
    [guest1, "g1"],
    [guest2, "g2"],
  ]) {
    const metrics = await readTransferChainMetrics(p);
    console.log(`  ${name} supply=${metrics.totalSupply} last_reward=${metrics.lastReward}`);
    if (metrics.totalSupply <= 1) {
      errors.push(`${name} transfer-poa total_supply did not grow (got ${metrics.totalSupply})`);
    }
    if (metrics.lastReward <= 0) {
      errors.push(`${name} transfer-poa last_reward still zero`);
    }
  }

  const hostBalBefore = await readBalanceMap(host);
  if ((hostBalBefore[hostPk] || 0) < 1) {
    errors.push(`transfer-poa host coinbase balance too low before transfer (got ${hostBalBefore[hostPk] || 0})`);
  }

  await host.fill("#pg-transfer-recipient", g2Pk);
  await host.click("#pg-transfer-action");
  await host.waitForTimeout(2500);

  let g2Received = false;
  for (let i = 0; i < 20; i += 1) {
    const g2Bal = await readBalanceMap(guest2);
    if ((g2Bal[g2Pk] || 0) >= 10) {
      g2Received = true;
      console.log(`  transfer-poa guest2 balance after transfer: ${g2Bal[g2Pk]}`);
      break;
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  if (!g2Received) {
    errors.push("transfer-poa guest2 did not show transferred balance (expected >= 10)");
  }

  const copyBtn = await host.$("#pg-copy-console");
  if (!copyBtn) {
    errors.push("transfer-poa host missing #pg-copy-console button");
  } else {
    const outBefore = await host.evaluate(() => document.getElementById("demo-output")?.textContent || "");
    await host.context().grantPermissions(["clipboard-read", "clipboard-write"], {
      origin: new URL(base).origin,
    });
    await copyBtn.click();
    await host.waitForFunction(
      () => document.getElementById("pg-copy-console")?.textContent === "Copied",
      null,
      { timeout: 3000 },
    );
    const clip = await host.evaluate(() => navigator.clipboard.readText());
    if (clip.trim() !== outBefore.trim()) {
      errors.push(
        `transfer-poa console copy mismatch (clipboard ${clip.length} chars, output ${outBefore.length} chars)`,
      );
    }
  }

  for (const [p, name] of [
    [host, "host"],
    [guest1, "g1"],
    [guest2, "g2"],
  ]) {
    const snap = await p.evaluate(() => ({
      text: document.getElementById("demo-output")?.textContent || "",
      hasErrorClass: document.getElementById("demo-output")?.classList.contains("demo-output-error") ?? false,
    }));
    assertPolishOutput(snap, name, errors, { maxSyncPull: 32 });
  }

  await host.close();
  await guest1.close();
  await guest2.close();
  return { label: "transfer-poa-3tab", peerId, chainSeed, errors };
}

async function runTransferPowScenario(browser, base) {
  const errors = [];
  const host = await browser.newPage();
  const guest1 = await browser.newPage();
  const guest2 = await browser.newPage();
  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    p.on("pageerror", (e) => errors.push(`${name} pageerror: ${e.message}`));
    p.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`${name} console: ${msg.text()}`);
    });
  }

  const hostUrl = new URL(base);
  hostUrl.searchParams.set("example", "live-transfer-pow");
  hostUrl.searchParams.set("preset", "transfer-pow");
  hostUrl.searchParams.set("blocktime", BLOCKTIME);
  await host.goto(hostUrl.href);
  await host.click("#pg-run");
  await host.waitForFunction(() => typeof window.__hostPeerId === "string" && window.__hostPeerId.length > 8, null, {
    timeout: STATUS_TIMEOUT_MS,
  });
  const peerId = await host.evaluate(() => window.__hostPeerId);
  const chainSeed = await host.evaluate(() => window.__playgroundChainSeed || "");
  if (!/^[0-9a-f]{64}$/.test(chainSeed)) {
    errors.push("transfer host missing chain seed");
  }

  await guest1.goto(guestUrl(base, peerId, "live-transfer-pow", "transfer-pow", chainSeed));
  await guest2.goto(guestUrl(base, peerId, "live-transfer-pow", "transfer-pow", chainSeed));

  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    try {
      await p.waitForFunction(
        () => {
          const el = document.getElementById("pg-connection-status");
          return el && !el.hidden && el.textContent.includes("2 peers");
        },
        null,
        { timeout: STATUS_TIMEOUT_MS },
      );
    } catch {
      errors.push(`${name} failed to reach 2-peer mesh`);
    }
  }

  await host.waitForTimeout(TRANSFER_WARMUP_MS);

  const hostPk = await readCoinbase(host);
  const g1Pk = await readCoinbase(guest1);
  const g2Pk = await readCoinbase(guest2);
  console.log(`  coinbases host=${hostPk.slice(0, 8)} g1=${g1Pk.slice(0, 8)} g2=${g2Pk.slice(0, 8)}`);
  if (!/^[0-9a-f]{64}$/.test(hostPk) || !/^[0-9a-f]{64}$/.test(g1Pk) || !/^[0-9a-f]{64}$/.test(g2Pk)) {
    errors.push("coinbase address missing or not 64-hex Schnorr");
  }
  if (new Set([hostPk, g1Pk, g2Pk]).size < 3) {
    errors.push("expected three distinct tab coinbase addresses");
  }

  const hostBalBefore = await readBalanceMap(host);
  if ((hostBalBefore[hostPk] || 0) < 1) {
    errors.push(`host coinbase balance too low before transfer (got ${hostBalBefore[hostPk] || 0})`);
  }

  await host.fill("#pg-transfer-recipient", g2Pk);
  await host.click("#pg-transfer-action");
  await host.waitForTimeout(2500);

  let g2Received = false;
  for (let i = 0; i < 20; i += 1) {
    const g2Bal = await readBalanceMap(guest2);
    if ((g2Bal[g2Pk] || 0) >= 10) {
      g2Received = true;
      console.log(`  guest2 balance after transfer: ${g2Bal[g2Pk]}`);
      break;
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  if (!g2Received) {
    errors.push("guest2 did not show transferred balance (expected >= 10)");
  }

  for (const [p, name] of [
    [host, "host"],
    [guest1, "g1"],
    [guest2, "g2"],
  ]) {
    const snap = await p.evaluate(() => ({
      text: document.getElementById("demo-output")?.textContent || "",
      hasErrorClass: document.getElementById("demo-output")?.classList.contains("demo-output-error") ?? false,
    }));
    assertPolishOutput(snap, name, errors, { maxSyncPull: 32 });
  }

  await host.close();
  await guest1.close();
  await guest2.close();
  return { label: "transfer-pow-3tab", peerId, chainSeed, errors };
}

async function assertDefaultBlocktimeUi(browser, base) {
  const page = await browser.newPage();
  const u = new URL(base);
  u.searchParams.set("example", "live-pow");
  u.searchParams.set("preset", "pow");
  await page.goto(u.href);
  await page.waitForSelector("#pg-blocktime-ms", { state: "attached" });
  const value = await page.$eval("#pg-blocktime-ms", (el) => el.value);
  await page.close();
  if (value !== "10000") {
    throw new Error(`default blocktime select expected 10000, got ${value}`);
  }
  console.log("default blocktime UI: 10s (10000ms)");
}

const runStarted = Date.now();
const { server, base } = await servePlayground();
try {
  const browser = await chromium.launch({ headless: true });
  await assertDefaultBlocktimeUi(browser, base);
  const results = [];
  results.push(
    await runPresetScenario(browser, base, {
      example: "live-pow",
      preset: "pow",
      label: "pow",
      requireConvergence: true,
    }),
  );
  results.push(await runTransferPowScenario(browser, base));
  results.push(await runTransferPoaScenario(browser, base));
  await browser.close();

  let failed = false;
  for (const r of results) {
    console.log(`\n=== ${r.label} (host ${r.peerId.slice(0, 8)} seed ${(r.chainSeed || "").slice(0, 8)}) ===`);
    if (r.errors.length === 0) {
      console.log("PASS: mesh, gossip, polish checks");
    } else {
      failed = true;
      for (const e of r.errors) console.log("FAIL:", e);
    }
  }
  console.log(`\nsmoke duration: ${((Date.now() - runStarted) / 1000).toFixed(1)}s`);
  process.exit(failed ? 1 : 0);
} finally {
  server.close();
}