import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';

import {
  LinkMesh,
  bytesToHex,
  hexToBytes,
  lxmf,
  reticulumLive,
  reticulumTransport,
} from '../src/index.ts';

const VECTORS = path.resolve(
  import.meta.dirname,
  '../../conformance/vectors',
);

function loadVector(name: string): any {
  return JSON.parse(fs.readFileSync(path.join(VECTORS, name), 'utf8'));
}

test('protocol.lxmf conformance vectors', () => {
  const vec = loadVector('protocol-lxmf.json');
  const { keys } = vec;
  const aliceBoxSec = hexToBytes(keys.alice_box_sec);
  const bobBoxSec = hexToBytes(keys.bob_box_sec);
  const bobBoxPub = hexToBytes(keys.bob_box_pub);
  const aliceSignSec = hexToBytes(keys.alice_sign_sec);
  const bobSignSec = hexToBytes(keys.bob_sign_sec);

  const built: lxmf.LxmfEnvelope[] = [];
  for (const item of vec.envelopes) {
    const exp = item.envelope;
    const got = lxmf.sealLxmf(
      exp.source,
      exp.destination,
      item.title,
      item.content,
      exp.timestamp,
      hexToBytes(item.nonce),
      aliceSignSec,
      aliceBoxSec,
      bobBoxPub,
      exp.stamp_difficulty,
    );
    assert.deepEqual(got, exp);
    assert.equal(lxmf.verifyLxmf(got, exp.stamp_difficulty), true);
    const opened = lxmf.openLxmf(got, bobBoxSec, exp.stamp_difficulty);
    assert.deepEqual(opened, {
      content: item.content,
      source: exp.source,
      timestamp: exp.timestamp,
      title: item.title,
    });
    assert.equal(lxmf.openLxmf(got, aliceBoxSec), null);
    built.push(got);
  }

  assert.equal(lxmf.verifyLxmf(built[0]!, 4), false);

  const rec = lxmf.createReceipt(
    built[0]!.digest,
    keys.bob_dest,
    bobSignSec,
    vec.receipt.delivered_at,
  );
  assert.deepEqual(rec, vec.receipt);
  assert.equal(
    lxmf.verifyReceipt(rec, built[0]!.digest, keys.bob_dest, keys.bob_sign_pub),
    true,
  );

  const node = new lxmf.PropagationNode(0, 8);
  assert.equal(node.store(built[1]!), vec.propagation.store_first);
  assert.equal(node.store(built[1]!), vec.propagation.store_dup);
  assert.equal(node.store(built[0]!), vec.propagation.store_second);
  assert.equal(node.recordReceipt(rec), true);
  assert.deepEqual(node.getReceipt(built[0]!.digest), rec);
  const synced = node.sync(keys.bob_dest);
  assert.deepEqual(
    synced.map((e) => e.digest),
    vec.propagation.sync_order,
  );
  assert.equal(node.pendingCount(keys.bob_dest), 0);
});

test('channel.reticulum.transport conformance vectors', () => {
  const vec = loadVector('channel-reticulum-transport.json');
  const { keys } = vec;
  const ts = vec.announce.timestamp;
  const ttl = vec.announce.expires_at - ts;
  const ann = reticulumTransport.createAnnounce(
    keys.bob_dest,
    hexToBytes(keys.bob_sign_sec),
    keys.bob_box_pub,
    'rnode',
    ts,
    ttl,
  );
  assert.deepEqual(ann, vec.announce);
  assert.equal(reticulumTransport.verifyAnnounce(ann, ts), true);
  assert.equal(reticulumTransport.verifyAnnounce(ann, ann.expires_at + 1), false);

  const fwd1 = reticulumTransport.forwardAnnounce(ann, 'auto', ts + 10);
  assert.deepEqual(fwd1, vec.forwarded_1);
  const fwd2 = reticulumTransport.forwardAnnounce(fwd1!, 'rnode', ts + 20);
  assert.deepEqual(fwd2, vec.forwarded_2);

  const now = ts + 20;
  const table = new reticulumTransport.PathTable();
  assert.equal(table.ingest(fwd2!, keys.relay_b, now), vec.path_table.ingest_2hop);
  assert.equal(table.ingest(fwd1!, keys.relay_b, now), vec.path_table.ingest_1hop_b);
  assert.equal(table.ingest(fwd1!, keys.relay_a, now), vec.path_table.ingest_1hop_a);
  const chosen = table.lookup(keys.bob_dest, now);
  assert.ok(chosen);
  assert.equal(chosen.next_hop, vec.path_table.chosen_next_hop);
  assert.equal(chosen.hops, vec.path_table.chosen_hops);
  assert.equal(table.lookup(keys.bob_dest, ann.expires_at + 100), null);

  const req = reticulumTransport.pathRequest(keys.bob_dest, keys.alice_dest, 'req-1');
  assert.deepEqual(req, vec.path_request);
  const resp = table.pathResponse(req, now, keys.relay_a, 'auto');
  assert.deepEqual(resp, vec.path_response);

  const relay = new reticulumTransport.TransportRelay(keys.relay_a, table);
  assert.deepEqual(relay.forward('pkt-1', keys.bob_dest, now), vec.relay.forward);
  assert.deepEqual(relay.forward('pkt-1', keys.bob_dest, now), vec.relay.duplicate);
  assert.deepEqual(relay.forward('pkt-2', keys.alice_dest, now), vec.relay.no_path);

  const mesh = new LinkMesh();
  assert.equal(mesh.join('tcp://10.0.0.1:4242'), true);
  assert.equal(mesh.join('tcp://10.0.0.2:4242'), true);
  const bridge = new reticulumTransport.ReticulumMeshBridge(relay);
  bridge.registerGateway(keys.relay_a, 'tcp://10.0.0.2:4242');
  const routed = bridge.routeGossip(
    mesh,
    'tcp://10.0.0.1:4242',
    keys.bob_dest,
    'pkt-mesh-1',
    'app.ping',
    { msg: 'hop' },
    now,
  );
  assert.deepEqual(routed, vec.mesh_bridge);
  assert.equal(table.prune(ann.expires_at + 100), 1);
});

test('channel.reticulum.live conformance vectors and loopback sockets', async () => {
  const vec = loadVector('channel-reticulum-live.json');
  const [c0, c1, c2, c3] = vec.cases;
  const enc = reticulumLive.kissEncode(hexToBytes(c0.payload_hex));
  assert.equal(bytesToHex(enc), c0.frame_hex);
  const dec = reticulumLive.kissDecode(enc);
  assert.equal(dec.cmd, c0.cmd);
  assert.equal(bytesToHex(dec.payload), c0.decoded_hex);

  const cmdEnc = reticulumLive.kissEncode(hexToBytes(c1.payload_hex), c1.cmd);
  assert.equal(bytesToHex(cmdEnc), c1.frame_hex);

  const maxEnc = reticulumLive.kissEncode(new Uint8Array(c2.payload_len).fill(0x41));
  assert.equal(maxEnc.length, c2.frame_len);

  const stream = hexToBytes(c3.stream_hex);
  const sdec = new reticulumLive.KissStreamDecoder();
  const frames = [
    ...sdec.feed(stream.slice(0, c3.split_at)),
    ...sdec.feed(stream.slice(c3.split_at)),
  ];
  assert.equal(frames.length, c3.frame_count);
  assert.deepEqual(
    frames.map((f) => f.cmd),
    c3.cmds,
  );
  assert.deepEqual(
    frames.map((f) => bytesToHex(f.payload)),
    c3.payloads_hex,
  );

  for (const rej of vec.rejects) {
    if (rej.frame_hex) {
      assert.throws(() => reticulumLive.kissDecode(hexToBytes(rej.frame_hex)));
    } else {
      assert.throws(() =>
        reticulumLive.kissEncode(new Uint8Array(rej.payload_len).fill(0x42)),
      );
    }
  }

  assert.equal(reticulumLive.isLiveSocketSupported(), true);

  // Live TCP loopback
  const tcpA = new reticulumLive.TcpReticulumBridge();
  const tcpB = new reticulumLive.TcpReticulumBridge();
  try {
    await tcpA.bind();
    const bAddr = await tcpB.bind();
    const payload = new Uint8Array([0x01, 0xc0, 0xdb, 0x54, 0x53]);
    const recvP = tcpB.recv(2000);
    await tcpA.sendTo(bAddr.host, bAddr.port, payload);
    const got = await recvP;
    assert.ok(got);
    assert.deepEqual(got, payload);
  } finally {
    await tcpA.close();
    await tcpB.close();
  }

  // Live UDP loopback
  const udpA = new reticulumLive.UdpReticulumBridge();
  const udpB = new reticulumLive.UdpReticulumBridge();
  try {
    await udpA.bind();
    const bAddr = await udpB.bind();
    const payload = new Uint8Array([0xc0, 0xdb, 0x55, 0x44, 0x50]);
    const recvP = udpB.recv(2000);
    await udpA.sendTo(bAddr.host, bAddr.port, payload);
    const got = await recvP;
    assert.ok(got);
    assert.deepEqual(got.payload, payload);
  } finally {
    await udpA.close();
    await udpB.close();
  }
});
