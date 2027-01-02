/**
 * @chaincraft/core — Level 0 wire protocol and Level 1 object semantics.
 *
 * Implements SPEC/wire-v1.md and SPEC/semantics-v1.md. Consensus, ledgers,
 * storage and the application layer are Level 2 and live in their own modules.
 */

export {
  ChaincraftError,
  CanonicalError,
  ProtocolError,
  FramingError,
} from './errors.ts';

export {
  type JsonValue,
  MAX_DEPTH,
  MAX_SAFE_INT,
  MIN_SAFE_INT,
  bytesToHex,
  canonicalBytes,
  canonicalJson,
  compareCodePoints,
  hexToBytes,
  parseJson,
  payloadDigest,
} from './canonical.ts';

export {
  type BuildOptions,
  type ParseOptions,
  Envelope,
  MAX_FUTURE_SKEW_MS,
  PROTOCOL_VERSION,
} from './envelope.ts';

export {
  FrameReader,
  MAX_FRAME_BYTES,
  MAX_UDP_BYTES,
  decodeDatagram,
  encodeDatagram,
  encodeFrame,
} from './framing.ts';

export {
  type SignResult,
  type SignatureAlgorithm,
  ALGORITHMS,
  ED25519,
  SCHNORR,
  isAlgorithm,
  publicKey,
  publicKeyHex,
  sign,
  verify,
} from './crypto.ts';

export * as control from './control.ts';

export { DEFAULT_CAPACITY, Deduplicator, SeenDigests } from './dedup.ts';

export { type StateMementoObject, StateMemento } from './memento.ts';

export {
  type SharedObject,
  BaseSharedObject,
  FRONTIER_FORMAT_VERSION,
  frontierDigest,
  merkleDigest,
  winsReplacement,
} from './object.ts';

export { type ApplyResult, ObjectRegistry } from './pipeline.ts';

export {
  Avalanche,
  DEFAULT_ALPHA as AVALANCHE_DEFAULT_ALPHA,
  DEFAULT_BETA as AVALANCHE_DEFAULT_BETA,
  DEFAULT_K as AVALANCHE_DEFAULT_K,
} from './consensusAvalanche.ts';
export { PBFT, DEFAULT_REPLICAS as PBFT_DEFAULT_REPLICAS } from './consensusPbft.ts';
export {
  Tendermint,
  DEFAULT_REPLICAS as TENDERMINT_DEFAULT_REPLICAS,
} from './consensusTendermint.ts';
export { HotStuff, DEFAULT_REPLICAS as HOTSTUFF_DEFAULT_REPLICAS } from './consensusHotstuff.ts';
export { ProofOfStake, DEFAULT_SEED, DEFAULT_VALIDATORS, proposerFor } from './consensusPos.ts';
export { ProofOfAuthority, blockId as poaBlockId, proposerFor as poaProposerFor } from './consensusPoa.ts';
export {
  Ouroboros,
  blockId as ouroborosBlockId,
  eligible as ouroborosEligible,
  epochOf as ouroborosEpochOf,
} from './consensusOuroboros.ts';
export {
  ProofOfTransfer,
  stackId as poxStackId,
  bidId as poxBidId,
  tenureId as poxTenureId,
  sortitionScore as poxSortitionScore,
  rewardCycle as poxRewardCycle,
} from './consensusPox.ts';
export { RandomnessBeacon, GENESIS_PREVIOUS, pulseId } from './consensusBeacon.ts';
export { ProofOfElapsedTime, ticketId as poetTicketId } from './consensusPoet.ts';
export { ProofOfWork, DEFAULT_DIFFICULTY, blockId, meetsWork } from './consensusPow.ts';
export { BalanceLedger, DEFAULT_ALLOCATIONS as BALANCE_DEFAULT_ALLOCATIONS } from './ledgerBalance.ts';
export { CrdtKv, MAX_KEYS as CRDT_MAX_KEYS, MAX_VALUE as CRDT_MAX_VALUE } from './crdt.ts';
export {
  DhtTable,
  K as DHT_K,
  MAX_VALUES as DHT_MAX_VALUES,
  MAX_VALUE_BYTES as DHT_MAX_VALUE_BYTES,
  WIRE_TYPE as DHT_WIRE_TYPE,
  type DhtTableState,
} from './dht.ts';
export { PubSub, MAX_MEMBERS, MAX_POSTS, MAX_ROOMS, MAX_TEXT } from './pubsub.ts';
export {
  ChatGroup,
  MAX_GROUPS as CHAT_MAX_GROUPS,
  MAX_MEMBERS as CHAT_MAX_MEMBERS,
  MAX_POSTS as CHAT_MAX_POSTS,
  MAX_TEXT as CHAT_MAX_TEXT,
  WIRE_TYPE as CHAT_WIRE_TYPE,
  type ChatGroupState,
} from './chat.ts';
export {
  TopicGroup,
  relayTargets,
  MAX_TOPICS,
  MAX_SUBSCRIBERS,
  MAX_POSTS as TOPIC_MAX_POSTS,
  MAX_TEXT as TOPIC_MAX_TEXT,
  WIRE_TYPE as TOPIC_WIRE_TYPE,
  type TopicGroupState,
} from './topic.ts';
export {
  Stream,
  MAX_BATCH,
  MAX_BROKERS,
  MAX_EVENTS,
  MAX_GROUPS,
  MAX_PARTITIONS,
  MAX_PAYLOAD,
  MAX_PRODUCERS,
  MAX_READ,
  MAX_STREAMS,
} from './stream.ts';
export { UtxoLedger, DEFAULT_ALLOCATIONS as UTXO_DEFAULT_ALLOCATIONS, transactionId } from './ledgerUtxo.ts';
export {
  TransferChain,
  blockId as transferBlockId,
  signTransfer,
  transactionId as transferTransactionId,
  transferSigningBytes,
  verifyTransfer,
  type ChainDriver,
} from './chain.ts';
export {
  BPS as REWARD_BPS,
  RewardSchedule,
  checkedMul as rewardCheckedMul,
  era as rewardEra,
  legacyScheduleReport,
  parseRewardSchedule,
} from './rewards.ts';
export {
  makeDriver,
  ouroTable,
  OURO_EPOCH,
  OURO_NONCE,
  POX_CYCLE,
  POX_SEED,
} from './chainDriver.ts';
export { PresetHandle, start as presetStart } from './preset.ts';
export {
  BLOCKTIME_DEFAULT_MS,
  BLOCKTIME_POW_MS,
  defaultBlockTimeMs,
} from './presetCore.ts';
export {
  advancePresetAuto,
  attachPresetAutoProducer,
  parseBlockTimeMs,
  type PresetAutoActions,
} from './presetAuto.ts';
export { Mempool, transactionId as mempoolTransactionId } from './mempool.ts';
export * as fees from './fees.ts';
export { MessageStore, isValidId as isValidStoreId } from './storage.ts';
export {
  type InboxItem,
  type ParsedAddress,
  LoopBus,
  LoopChannel,
  MAX_LOOP_BYTES,
  isConnectAllowed as isChannelConnectAllowed,
  parseAddress,
} from './channel.ts';
export {
  AdapterBus,
  AdapterChannel,
  UdpLink,
  MAX_FORUM_BYTES,
  MAX_MAIL_BYTES,
  MAX_PIPE_BYTES,
  MAX_UDP_PAYLOAD,
  MAX_WEBRTC_BYTES,
} from './adapters.ts';
export {
  DATA_PAYLOAD_LEN,
  DEFAULT_MAX_ENVELOPE_BYTES,
  DEFAULT_MAX_FRAGMENTS,
  MESHTASTIC_PORTNUM,
  FragmentBuffer,
  type MeshtasticChannel,
  type ParsedFragment,
  meshtasticBus,
  parseFragment,
  splitEnvelope,
} from './meshtastic.ts';
export {
  MAX_PACKET_BYTES,
  DEFAULT_MAX_CHUNKS,
  DEFAULT_MAX_FILE_BYTES,
  MSG_AAD,
  FILE_AAD,
  reticulumBus,
  type ReticulumChannel,
  AutoDirectory,
  sealMessage,
  openMessage,
  splitFile,
  FileBuffer,
  openFile,
  route,
  parseFragment as parseReticulumFragment,
  type ParsedFragment as ParsedReticulumFragment,
  type Announcement,
} from './reticulum.ts';
export { NodeSession } from './cli.ts';
export {
  BitTorrentClient,
  Swarm,
  WIRE_TYPE,
  MAX_NAME_LEN,
  MAX_PEER_ID_LEN,
  infoHash,
  pieceHash,
  splitPayload,
} from './bittorrent.ts';
export { Mesh } from './mesh.ts';
export {
  DEFAULT_PEER_ORIGIN,
  PEER_KEY,
  EnvelopeRelay,
  fetchPeerId,
  isPeerId,
  parsePeerIdBody,
  peerOptions,
  type PeerOptions,
  type RelayItem,
} from './peer.ts';
export { HOP_CAP, LinkMesh, helloCaps, type HybridItem } from './hybrid.ts';
export {
  type CodecResult as NatCodecResult,
  type HandleOut as NatHandle,
  type NatMessage,
  type ParsedBinding,
  type Punch as NatPunch,
  type RelayOut as NatRelay,
  APP_NAT,
  NatTraversal,
  PUNCH_HEX,
  bindingRequest,
  bindingSuccess,
  parseBindingResponse,
} from './nat.ts';
export * as ecdsa from './ecdsa.ts';
export * as vdf from './vdf.ts';
export * as vrf from './vrf.ts';
export * as box from './box.ts';
export * as lxmf from './lxmf.ts';
export * as reticulumTransport from './reticulumTransport.ts';
export * as reticulumLive from './reticulumLive.ts';
export {
  AddressBook,
  LocalDiscovery,
  DEFAULT_CAPACITY as DISCOVERY_DEFAULT_CAPACITY,
  DEFAULT_TIMEOUT_MS as DISCOVERY_DEFAULT_TIMEOUT_MS,
  isValidAddress,
  isConnectAllowed,
  isResolvedIpAllowed,
} from './discovery.ts';
export {
  BanSet,
  classifyInbound,
  DEFAULT_BAN_TTL_MS,
  DEFAULT_STRIKE_LIMIT,
  MAX_TRACKED as BAN_MAX_TRACKED,
  type BanPeerState,
  type BanSetState,
  type ClassifyResult,
} from './ban.ts';

export {
  type Manifest,
  FEATURES,
  IMPL,
  LANGUAGE,
  VERSION,
  WIRE_VERSION,
  manifest,
} from './features.ts';

export * as reticulumLink from './reticulumLink.ts';
export * as reticulumResource from './reticulumResource.ts';
