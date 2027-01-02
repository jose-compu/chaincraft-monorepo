/** Conformance and unit tests for channel.reticulum.link and channel.reticulum.resource. */

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { bytesToHex, hexToBytes } from '../src/canonical.ts';
import * as crypto from '../src/crypto.ts';
import {
  BufferMux,
  LinkChannel,
  LinkRelayTable,
  ReplayWindow,
  ReticulumLink,
  deriveSessionKeys,
  keepaliveIntervalMs,
} from '../src/reticulumLink.ts';
import {
  ResourceReceiver,
  ResourceSender,
  compressRawDeflate,
  decodeSackBitmap,
  decompressRawDeflate,
  encodeSackBitmap,
} from '../src/reticulumResource.ts';

const VECTORS = join(dirname(fileURLToPath(import.meta.url)), '../../conformance/vectors');

function makeActivePair(): [ReticulumLink, ReticulumLink] {
  const dest = hexToBytes('0102030405060708090a0b0c0d0e0f10');
  const respSec = new Uint8Array(32).fill(0x11);
  const respPub = crypto.publicKey(crypto.ED25519, respSec);
  const initEphem = new Uint8Array(32).fill(0x33);
  const respEphem = new Uint8Array(32).fill(0x44);
  const nonce = hexToBytes('a0a1a2a3a4a5a6a7a8a9aaabacadaeaf');
  const [initLink, req] = ReticulumLink.initiate(dest, respPub, initEphem, nonce, 1000);
  const [respLink, proof] = ReticulumLink.respond(dest, respSec, respEphem, req, 1025);
  const rtt = initLink.handleProof(proof, 1080);
  respLink.handleFrame(rtt, 1120);
  return [initLink, respLink];
}

test('channel.reticulum.link conformance vectors', () => {
  const vec = JSON.parse(readFileSync(join(VECTORS, 'channel-reticulum-link.json'), 'utf8'));
  const hs = vec.handshake;

  const dest = hexToBytes(hs.destination);
  const respSec = hexToBytes(hs.responder_sign_sec);
  const respPub = hexToBytes(hs.responder_sign_pub);
  const initSec = hexToBytes(hs.initiator_sign_sec);
  const initEphem = hexToBytes(hs.initiator_ephem_sec);
  const respEphem = hexToBytes(hs.responder_ephem_sec);
  const nonce = hexToBytes(hs.nonce);

  const [initLink, req] = ReticulumLink.initiate(
    dest,
    respPub,
    initEphem,
    nonce,
    hs.t_init_ms,
    hs.mtu,
  );
  assert.equal(bytesToHex(req), hs.request_frame);
  assert.equal(bytesToHex(initLink.linkId), hs.link_id);

  const [respLink, proof] = ReticulumLink.respond(
    dest,
    respSec,
    respEphem,
    req,
    hs.t_respond_ms,
  );
  assert.equal(bytesToHex(proof), hs.proof_frame);
  assert.equal(bytesToHex(respLink.transcriptHash!), hs.transcript_hash);

  const rtt = initLink.handleProof(proof, hs.t_proof_ms);
  assert.equal(bytesToHex(rtt), hs.rtt_frame);
  assert.equal(initLink.rttMs, hs.expected_initiator_rtt_ms);

  const rttEv = respLink.handleFrame(rtt, hs.t_rtt_ms);
  assert.equal(rttEv.kind, 'rtt');
  if (rttEv.kind === 'rtt') assert.equal(rttEv.rttMs, hs.expected_responder_rtt_ms);

  const idFrame = initLink.sendIdentify(initSec);
  assert.equal(bytesToHex(idFrame), hs.identify_frame);
  const idEv = respLink.handleFrame(idFrame, 1140);
  assert.equal(idEv.kind, 'identify');
  if (idEv.kind === 'identify') assert.equal(bytesToHex(idEv.signPub), hs.initiator_sign_pub);

  const dataFrame = initLink.sendData(hexToBytes(hs.data_payload));
  assert.equal(bytesToHex(dataFrame), hs.data_frame);
  const dataEv = respLink.handleFrame(dataFrame, 1160);
  assert.equal(dataEv.kind, 'data');
  if (dataEv.kind === 'data') assert.equal(bytesToHex(dataEv.payload), hs.data_payload);

  const td = respLink.close(hs.teardown_reason);
  assert.equal(bytesToHex(td), hs.teardown_frame);
  const tdEv = initLink.handleFrame(td, 1210);
  assert.equal(tdEv.kind, 'teardown');
  assert.equal(initLink.state, 'CLOSED');
  assert.equal(respLink.state, 'CLOSED');

  for (const c of vec.keepalive_cases) {
    assert.equal(keepaliveIntervalMs(c.rtt_ms), c.expected_ms);
  }
});

test('channel.reticulum.link security, Channel, and BufferMux', () => {
  assert.throws(() => deriveSessionKeys(new Uint8Array(32), new Uint8Array(32), new Uint8Array(32)));

  const [initLink, respLink] = makeActivePair();
  const f0 = initLink.sendData(new TextEncoder().encode('m0'));
  const f1 = initLink.sendData(new TextEncoder().encode('m1'));
  const tampered = f1.slice();
  tampered[tampered.length - 1]! ^= 0xff;
  assert.throws(() => respLink.handleFrame(tampered, 2002));
  const e1 = respLink.handleFrame(f1, 2003);
  assert.equal(e1.kind, 'data');
  const e0 = respLink.handleFrame(f0, 2004);
  assert.equal(e0.kind, 'data');
  assert.throws(() => respLink.handleFrame(f0, 2005));

  const rw = new ReplayWindow(64);
  rw.accept(100n);
  assert.equal(rw.check(36n), false);
  assert.equal(rw.check(37n), true);

  const rt = new LinkRelayTable(2, 1000);
  assert.equal(rt.record(new Uint8Array(16).fill(1), 'peerA', 2, 100), true);
  assert.equal(rt.record(new Uint8Array(16).fill(2), 'peerB', 1, 100), true);
  assert.equal(rt.record(new Uint8Array(16).fill(3), 'peerC', 1, 100), false);
  assert.equal(rt.lookup(new Uint8Array(16).fill(2), 1101), null);

  const [init2, resp2] = makeActivePair();
  const chA = new LinkChannel(init2, 8, 2);
  const chB = new LinkChannel(resp2, 8, 2);
  const [, cf0] = chA.send(42, new TextEncoder().encode('first'), 2000);
  const [, cf1] = chA.send(42, new TextEncoder().encode('second'), 2001);
  const ev1 = chB.link.handleFrame(cf1, 2002);
  assert.equal(ev1.kind, 'data');
  const [d1, acks1] = chB.receivePayload(ev1.kind === 'data' ? ev1.payload : new Uint8Array());
  assert.equal(d1.length, 0);
  const ev0 = chB.link.handleFrame(cf0, 2003);
  assert.equal(ev0.kind, 'data');
  const [d0, acks0] = chB.receivePayload(ev0.kind === 'data' ? ev0.payload : new Uint8Array());
  assert.equal(d0.length, 2);

  for (const ack of [...acks1, ...acks0]) {
    const aev = chA.link.handleFrame(ack, 2005);
    if (aev.kind === 'data') chA.receivePayload(aev.payload);
  }

  const muxA = new BufferMux(chA, 16, 32);
  const muxB = new BufferMux(chB, 16, 32);
  assert.throws(() => muxA.write(1, new Uint8Array(17), 2010));
  const frames = muxA.write(1, new TextEncoder().encode('hello world!'), 2010, true);
  for (const fr of frames) {
    const dev = chB.link.handleFrame(fr, 2011);
    if (dev.kind === 'data') {
      const [delivs] = chB.receivePayload(dev.payload);
      for (const m of delivs) muxB.onChannelMessage(m.msgType, m.payload);
    }
  }
  const [c1, eof1, cred] = muxB.read(1, 5, 2012);
  assert.equal(new TextDecoder().decode(c1), 'hello');
  assert.equal(eof1, false);
  assert.equal(cred.length, 1);
  const [c2, eof2] = muxB.read(1, 32, 2013);
  assert.equal(new TextDecoder().decode(c2), ' world!');
  assert.equal(eof2, true);
});

test('channel.reticulum.resource conformance vectors and resume', () => {
  const vec = JSON.parse(readFileSync(join(VECTORS, 'channel-reticulum-resource.json'), 'utf8'));
  const tr = vec.transfer;
  const sack = vec.sack;

  const bm = encodeSackBitmap(new Set(sack.received), sack.base_index, sack.total_parts);
  assert.equal(bytesToHex(bm), sack.bitmap_hex);
  const decoded = decodeSackBitmap(bm, sack.base_index, sack.total_parts);
  assert.deepEqual(Array.from(decoded).sort((a, b) => a - b), sack.received);
  assert.throws(() =>
    decodeSackBitmap(hexToBytes(sack.invalid_padding_hex), sack.base_index, sack.total_parts),
  );

  const advFrame = hexToBytes(tr.adv_frame);
  const partFrames: Uint8Array[] = tr.part_frames.map((h: string) => hexToBytes(h));
  const peerPub = new Uint8Array(32).fill(0xaa);

  const rx = new ResourceReceiver();
  const [out0, ev0] = rx.handleFrame(advFrame, 1000, peerPub);
  assert.equal(ev0, null);
  assert.equal(out0[0]![0], 0x21);

  let proofOut: Uint8Array | null = null;
  let completeData: Uint8Array | null = null;
  for (const pf of [...partFrames].reverse()) {
    const [out, ev] = rx.handleFrame(pf, 1020, peerPub);
    if (ev && ev.event === 'complete') {
      completeData = ev.data;
      proofOut = out[0]!;
    }
  }
  assert.ok(completeData);
  assert.equal(bytesToHex(completeData), tr.orig_payload_hex);
  assert.equal(bytesToHex(proofOut!), tr.proof_frame);

  // Checkpoint resume
  const rx2 = new ResourceReceiver();
  rx2.handleFrame(advFrame, 1000, peerPub);
  rx2.handleFrame(partFrames[0]!, 1010, peerPub);
  rx2.handleFrame(partFrames[2]!, 1011, peerPub);
  const cp = rx2.exportCheckpoint(
    hexToBytes(tr.resource_id),
    new Uint8Array(32).fill(0x55),
    new Uint8Array(12).fill(0x77),
  );

  const rx3 = new ResourceReceiver();
  rx3.importCheckpoint(cp, new Uint8Array(32).fill(0x55));
  const [outRes] = rx3.handleFrame(advFrame, 1050, peerPub);

  const sender = ResourceSender.create(
    hexToBytes(tr.orig_payload_hex),
    tr.kind,
    tr.link_mtu,
    tr.expires_at,
  );
  const missing = sender.handleFrame(outRes[0]!, 1060);
  assert.equal(missing.length, 2);

  // Raw DEFLATE roundtrip + error rejection
  const rawIn = new TextEncoder().encode('hello '.repeat(50));
  const comp = compressRawDeflate(rawIn);
  assert.deepEqual(decompressRawDeflate(comp, rawIn.length), rawIn);
  const withTrail = new Uint8Array(comp.length + 1);
  withTrail.set(comp);
  assert.throws(() => decompressRawDeflate(withTrail, rawIn.length));
  assert.throws(() => decompressRawDeflate(comp, 10));
  assert.throws(() => decompressRawDeflate(comp.subarray(0, comp.length - 2), rawIn.length));
});
