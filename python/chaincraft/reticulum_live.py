"""RNode KISS framing and live TCP/UDP Reticulum peer bridges — SPEC/features/channel-reticulum-live.md."""

from __future__ import annotations

import socket
from typing import Any, Dict, List, Optional, Tuple

from .envelope import ProtocolError
from .reticulum import MAX_PACKET_BYTES

__all__ = [
    "KISS_FEND",
    "KISS_FESC",
    "KISS_TFEND",
    "KISS_TFESC",
    "KISS_CMD_DATA",
    "KISS_CMD_TXDELAY",
    "KISS_CMD_P",
    "KISS_CMD_SLOTTIME",
    "KISS_CMD_TXTAIL",
    "KISS_CMD_FULLDUPLEX",
    "KISS_CMD_READY",
    "KISS_CMD_RETURN",
    "RNODE_LORA_MTU",
    "kiss_encode",
    "kiss_decode",
    "KissStreamDecoder",
    "TcpReticulumBridge",
    "UdpReticulumBridge",
]

KISS_FEND = 0xC0
KISS_FESC = 0xDB
KISS_TFEND = 0xDC
KISS_TFESC = 0xDD

KISS_CMD_DATA = 0x00
KISS_CMD_TXDELAY = 0x01
KISS_CMD_P = 0x02
KISS_CMD_SLOTTIME = 0x03
KISS_CMD_TXTAIL = 0x04
KISS_CMD_FULLDUPLEX = 0x05
KISS_CMD_READY = 0x0F
KISS_CMD_RETURN = 0xFF

RNODE_LORA_MTU = 500


def kiss_encode(
    payload: bytes,
    cmd: int = KISS_CMD_DATA,
    mtu: int = RNODE_LORA_MTU,
) -> bytes:
    if isinstance(cmd, bool) or not isinstance(cmd, int) or cmd < 0 or cmd > 0xFF:
        raise ProtocolError("cmd must be 0..=255")
    if isinstance(mtu, bool) or not isinstance(mtu, int) or mtu < 1:
        raise ProtocolError("mtu must be at least 1")
    if cmd == KISS_CMD_DATA and len(payload) == 0:
        raise ProtocolError("KISS data frame payload cannot be empty")
    if len(payload) > mtu:
        raise ProtocolError("KISS payload exceeds MTU")

    out = bytearray([KISS_FEND, cmd])
    for byte in payload:
        if byte == KISS_FEND:
            out.append(KISS_FESC)
            out.append(KISS_TFEND)
        elif byte == KISS_FESC:
            out.append(KISS_FESC)
            out.append(KISS_TFESC)
        else:
            out.append(byte)
    out.append(KISS_FEND)
    return bytes(out)


def kiss_decode(frame: bytes, mtu: int = RNODE_LORA_MTU) -> Dict[str, Any]:
    if isinstance(mtu, bool) or not isinstance(mtu, int) or mtu < 1:
        raise ProtocolError("mtu must be at least 1")
    if len(frame) < 3 or frame[0] != KISS_FEND or frame[-1] != KISS_FEND:
        raise ProtocolError("invalid KISS frame boundaries")
    cmd = frame[1]
    body = frame[2:-1]
    payload = bytearray()
    i = 0
    while i < len(body):
        b = body[i]
        if b == KISS_FEND:
            raise ProtocolError("unescaped FEND inside KISS frame")
        if b == KISS_FESC:
            i += 1
            if i >= len(body):
                raise ProtocolError("dangling FESC in KISS frame")
            esc = body[i]
            if esc == KISS_TFEND:
                payload.append(KISS_FEND)
            elif esc == KISS_TFESC:
                payload.append(KISS_FESC)
            else:
                raise ProtocolError("invalid KISS escape byte")
        else:
            payload.append(b)
        i += 1

    if cmd == KISS_CMD_DATA and len(payload) == 0:
        raise ProtocolError("empty KISS data payload")
    if len(payload) > mtu:
        raise ProtocolError("decoded KISS payload exceeds MTU")
    return {"cmd": cmd, "payload": bytes(payload)}


class KissStreamDecoder:
    def __init__(self, mtu: int = RNODE_LORA_MTU) -> None:
        if isinstance(mtu, bool) or not isinstance(mtu, int) or mtu < 1:
            raise ProtocolError("mtu must be at least 1")
        self.mtu = mtu
        self._in_frame = False
        self._buf = bytearray()

    def feed(self, chunk: bytes) -> List[Dict[str, Any]]:
        frames: List[Dict[str, Any]] = []
        for byte in chunk:
            if byte == KISS_FEND:
                if self._in_frame and len(self._buf) > 0:
                    raw = bytes([KISS_FEND]) + bytes(self._buf) + bytes([KISS_FEND])
                    self._buf.clear()
                    self._in_frame = False
                    frames.append(kiss_decode(raw, mtu=self.mtu))
                else:
                    self._buf.clear()
                    self._in_frame = True
            elif self._in_frame:
                self._buf.append(byte)
                if len(self._buf) > (self.mtu * 2) + 4:
                    self._buf.clear()
                    self._in_frame = False
                    raise ProtocolError("KISS stream frame exceeds maximum encoded size")
        return frames


class TcpReticulumBridge:
    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 0,
        mtu: int = MAX_PACKET_BYTES,
    ) -> None:
        self.mtu = mtu
        self._sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self._sock.bind((host, port))
        self._sock.listen(8)
        self.address: Tuple[str, int] = self._sock.getsockname()

    def send_to(self, host: str, port: int, payload: bytes, timeout: float = 2.0) -> None:
        frame = kiss_encode(payload, cmd=KISS_CMD_DATA, mtu=self.mtu)
        with socket.create_connection((host, port), timeout=timeout) as conn:
            conn.sendall(frame)

    def recv(self, timeout: float = 2.0) -> Optional[bytes]:
        self._sock.settimeout(timeout)
        try:
            conn, _ = self._sock.accept()
        except socket.timeout:
            return None
        with conn:
            conn.settimeout(timeout)
            decoder = KissStreamDecoder(mtu=self.mtu)
            while True:
                data = conn.recv(2048)
                if not data:
                    return None
                frames = decoder.feed(data)
                if frames:
                    return frames[0]["payload"]

    def close(self) -> None:
        self._sock.close()


class UdpReticulumBridge:
    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 0,
        mtu: int = MAX_PACKET_BYTES,
    ) -> None:
        self.mtu = mtu
        self._sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self._sock.bind((host, port))
        self.address: Tuple[str, int] = self._sock.getsockname()

    def send_to(self, host: str, port: int, payload: bytes) -> None:
        frame = kiss_encode(payload, cmd=KISS_CMD_DATA, mtu=self.mtu)
        self._sock.sendto(frame, (host, port))

    def recv(self, timeout: float = 2.0) -> Optional[Tuple[bytes, Tuple[str, int]]]:
        self._sock.settimeout(timeout)
        try:
            data, addr = self._sock.recvfrom(4096)
        except socket.timeout:
            return None
        decoded = kiss_decode(data, mtu=self.mtu)
        return decoded["payload"], addr

    def close(self) -> None:
        self._sock.close()
