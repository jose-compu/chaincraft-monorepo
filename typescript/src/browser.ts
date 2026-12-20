/**
 * Browser entry for @chaincraft/core.
 *
 * No TCP mesh and no UDP socket. PeerJS options default to the public
 * broker at DEFAULT_PEER_ORIGIN. Opening the data channel is the caller's
 * `new Peer(id, peerOptions())`.
 */

export {
  canonicalJson,
  parseJson,
  canonicalBytes,
  payloadDigest,
  bytesToHex,
  hexToBytes,
} from './canonical.ts';
export { Envelope } from './envelope.ts';
export { BaseSharedObject } from './object.ts';
export { parseAddress } from './channel.ts';
export { BrowserMesh, MemoryLink } from './browserMesh.ts';
export {
  DEFAULT_PEER_ORIGIN,
  PEER_KEY,
  EnvelopeRelay,
  fetchPeerId,
  isPeerId,
  parsePeerIdBody,
  parseSignal,
  peerOptions,
  peerSocketUrl,
  type PeerOptions,
  type RelayItem,
} from './peer.ts';
export { BrowserPresetHandle, startBrowser, type BrowserLink } from './browserPreset.ts';
export { signTransfer } from './chain.ts';
export { sign, publicKey, publicKeyHex, SCHNORR } from './crypto.ts';
export {
  BLOCKTIME_DEFAULT_MS,
  BLOCKTIME_POW_MS,
  defaultBlockTimeMs,
} from './presetCore.ts';
export { openPeerSession, type OpenPeerSessionOptions, type PeerSession } from './openPeerSession.ts';