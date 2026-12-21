#!/usr/bin/env node
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const BLOCKTIME = "800";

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
  u.searchParams.set("blocktime", BLOCKTIME);
  return u.href;
}

async function runPresetScenario(browser, base, { example, preset, label }) {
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
    timeout: 90000,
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
  const statusTimeout = 120000;
  for (const [p, name] of [[host, "host"], [guest1, "g1"], [guest2, "g2"]]) {
    try {
      await p.waitForFunction(
        (needle) => {
          const el = document.getElementById("pg-connection-status");
          return el && !el.hidden && el.textContent.includes(needle);
        },
        statusNeedle,
        { timeout: statusTimeout },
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
        { timeout: statusTimeout },
      );
    } catch {
      const out = await p.evaluate(() => document.getElementById("demo-output")?.textContent || "");
      errors.push(`${name} missing gossip block log: ${out.slice(-500)}`);
    }
  }

  const readHeight = async (p) =>
    p.evaluate(() => {
      const out = document.getElementById("demo-output")?.textContent || "";
      const matches = [...out.matchAll(/"height":(\d+)/g)].map((m) => Number(m[1]));
      return matches.length ? Math.max(...matches) : 0;
    });

  const waitHeights = async () => {
    for (let i = 0; i < 90; i += 1) {
      const hh = await readHeight(host);
      const h1 = await readHeight(guest1);
      const h2 = await readHeight(guest2);
      if (hh >= 1 && h1 >= 1 && h2 >= 1) {
        const spread = Math.max(hh, h1, h2) - Math.min(hh, h1, h2);
        if (spread <= 3) return { hh, h1, h2 };
      }
      await new Promise((r) => setTimeout(r, 1000));
    }
    return null;
  };

  const heights = await waitHeights();
  if (!heights) {
    const hh = await readHeight(host);
    const h1 = await readHeight(guest1);
    const h2 = await readHeight(guest2);
    errors.push(`height mismatch host=${hh} g1=${h1} g2=${h2} (expected all >= 1, spread <= 3)`);
  } else {
    console.log(`  heights host=${heights.hh} g1=${heights.h1} g2=${heights.h2}`);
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
    if (snap.hasErrorClass) errors.push(`${name} demo-output-error class set`);
    if (snap.text.includes("Channel is closed")) {
      errors.push(`${name} output contains 'Channel is closed'`);
    }
    if (/height \?/.test(snap.text)) {
      errors.push(`${name} output contains 'height ?' placeholder`);
    }
  }

  await host.close();
  await guest1.close();
  await guest2.close();

  return { label, peerId, errors };
}

const { server, base } = await servePlayground();
try {
  const browser = await chromium.launch({ headless: true });
  const results = [];
  results.push(await runPresetScenario(browser, base, { example: "live-pow", preset: "pow", label: "pow" }));
  results.push(
    await runPresetScenario(browser, base, {
      example: "live-transfer-pow",
      preset: "transfer-pow",
      label: "transfer-pow",
    }),
  );
  await browser.close();

  let failed = false;
  for (const r of results) {
    console.log(`\n=== ${r.label} (host ${r.peerId.slice(0, 8)}) ===`);
    if (r.errors.length === 0) {
      console.log("PASS: 3-tab mesh, gossip logs, heights, no BC/error/height? polish issues");
    } else {
      failed = true;
      for (const e of r.errors) console.log("FAIL:", e);
    }
  }
  process.exit(failed ? 1 : 0);
} finally {
  server.close();
}