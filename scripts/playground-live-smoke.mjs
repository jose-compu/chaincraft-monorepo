#!/usr/bin/env node
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
/** 500ms blocks for smoke; production UI default remains 10s. */
const BLOCKTIME_MS = "500";
const MIN_CONVERGED_HEIGHT = 2;
const MAX_HEIGHT_SPREAD = 2;
const HOST_PEER_TIMEOUT_MS = 18_000;
const MESH_TIMEOUT_MS = 14_000;
const GOSSIP_TIMEOUT_MS = 10_000;
const PRE_GOSSIP_WARMUP_MS = 1_500;
const POST_GOSSIP_WARMUP_MS = 800;
const CONVERGE_POLL_MS = 250;
const CONVERGE_MAX_POLLS = 12;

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

function guestUrl(base, peerId, example, preset) {
  const u = new URL(base);
  u.searchParams.set("example", example);
  u.searchParams.set("preset", preset);
  u.searchParams.set("peer", peerId);
  u.searchParams.set("blocktime", BLOCKTIME_MS);
  return u.href;
}

function assertPolishOutput(snap, name, errors) {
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
  if (snap.text.includes("sync pull: resent")) {
    errors.push(`${name} legacy pgCtrl sync pull logs present`);
  }
  const digestSyncLogs = snap.text.match(/digest-sync: sent/g);
  if (digestSyncLogs && digestSyncLogs.length > 4) {
    errors.push(`${name} excessive digest-sync logs (${digestSyncLogs.length})`);
  }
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
  hostUrl.searchParams.set("blocktime", BLOCKTIME_MS);
  await host.goto(hostUrl.href);
  await host.click("#pg-run");
  await host.waitForFunction(() => typeof window.__hostPeerId === "string" && window.__hostPeerId.length > 8, null, {
    timeout: HOST_PEER_TIMEOUT_MS,
  });
  const peerId = await host.evaluate(() => window.__hostPeerId);
  const guest1 = await browser.newPage();
  const guest2 = await browser.newPage();
  for (const [p, name] of [[guest1, "g1"], [guest2, "g2"]]) {
    p.on("pageerror", (e) => errors.push(`${name} pageerror: ${e.message}`));
    p.on("console", (msg) => {
      if (msg.type() === "error") errors.push(`${name} console: ${msg.text()}`);
    });
    await p.goto(guestUrl(base, peerId, example, preset));
  }

  const statusNeedle = "2 peers";
  await Promise.all(
    [
      [host, "host"],
      [guest1, "g1"],
      [guest2, "g2"],
    ].map(async ([p, name]) => {
      try {
        await p.waitForFunction(
          (needle) => {
            const el = document.getElementById("pg-connection-status");
            return el && !el.hidden && el.textContent.includes(needle);
          },
          statusNeedle,
          { timeout: MESH_TIMEOUT_MS },
        );
      } catch {
        const txt = await p.evaluate(() => document.getElementById("pg-connection-status")?.textContent || "");
        errors.push(`${name} missing '${statusNeedle}' status (got '${txt}')`);
      }
    }),
  );

  await Promise.all([host.waitForTimeout(PRE_GOSSIP_WARMUP_MS), guest1.waitForTimeout(PRE_GOSSIP_WARMUP_MS), guest2.waitForTimeout(PRE_GOSSIP_WARMUP_MS)]);

  const gossipNeedle = "(gossip)";
  await Promise.all(
    [
      [guest1, "g1"],
      [guest2, "g2"],
    ].map(async ([p, name]) => {
      try {
        await p.waitForFunction(
          (needle) => (document.getElementById("demo-output")?.textContent || "").includes(needle),
          gossipNeedle,
          { timeout: GOSSIP_TIMEOUT_MS },
        );
      } catch {
        const out = await p.evaluate(() => document.getElementById("demo-output")?.textContent || "");
        errors.push(`${name} missing gossip block log: ${out.slice(-500)}`);
      }
    }),
  );

  await host.waitForTimeout(POST_GOSSIP_WARMUP_MS);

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
        if (spread <= MAX_HEIGHT_SPREAD) {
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
        `height not converged host=${hh} g1=${h1} g2=${h2} (expected spread <= ${MAX_HEIGHT_SPREAD} and height >= ${MIN_CONVERGED_HEIGHT})`,
      );
    } else {
      console.log(`  converged host=${heights.hh} g1=${heights.h1} g2=${heights.h2} spread=${heights.spread}`);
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

  return { label, peerId, errors };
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
  results.push(
    await runPresetScenario(browser, base, {
      example: "live-transfer-pow",
      preset: "transfer-pow",
      label: "transfer-pow",
      requireConvergence: false,
    }),
  );
  await browser.close();

  let failed = false;
  for (const r of results) {
    console.log(`\n=== ${r.label} (host ${r.peerId.slice(0, 8)}) ===`);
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