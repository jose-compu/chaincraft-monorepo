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
export * as lxmf from './lxmf.ts';
export * as reticulumTransport from './reticulumTransport.ts';
export {
  KISS_FEND,
  KISS_FESC,
  KISS_TFEND,
  KISS_TFESC,
  KISS_CMD_DATA,
  KISS_CMD_TXDELAY,
  KISS_CMD_P,
  KISS_CMD_SLOTTIME,
  KISS_CMD_TXTAIL,
  KISS_CMD_FULLDUPLEX,
  KISS_CMD_READY,
  KISS_CMD_RETURN,
  RNODE_LORA_MTU,
  isLiveSocketSupported,
  kissEncode,
  kissDecode,
  KissStreamDecoder,
  type KissFrame,
} from './kiss.ts';
export * as reticulumLink from './reticulumLink.ts';
export * as reticulumResource from './reticulumResource.ts';
