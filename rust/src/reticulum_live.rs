//! RNode KISS framing and live TCP/UDP Reticulum peer bridges (SPEC/features/channel-reticulum-live.md).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::reticulum::MAX_PACKET_BYTES;

pub const KISS_FEND: u8 = 0xC0;
pub const KISS_FESC: u8 = 0xDB;
pub const KISS_TFEND: u8 = 0xDC;
pub const KISS_TFESC: u8 = 0xDD;

pub const KISS_CMD_DATA: u8 = 0x00;
pub const KISS_CMD_TXDELAY: u8 = 0x01;
pub const KISS_CMD_P: u8 = 0x02;
pub const KISS_CMD_SLOTTIME: u8 = 0x03;
pub const KISS_CMD_TXTAIL: u8 = 0x04;
pub const KISS_CMD_FULLDUPLEX: u8 = 0x05;
pub const KISS_CMD_READY: u8 = 0x0F;
pub const KISS_CMD_RETURN: u8 = 0xFF;

pub const RNODE_LORA_MTU: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KissFrame {
    pub cmd: u8,
    pub payload: Vec<u8>,
}

pub fn kiss_encode(payload: &[u8], cmd: u8, mtu: usize) -> Result<Vec<u8>> {
    if mtu < 1 {
        return Err(Error::protocol("mtu must be at least 1"));
    }
    if cmd == KISS_CMD_DATA && payload.is_empty() {
        return Err(Error::protocol("KISS data frame payload cannot be empty"));
    }
    if payload.len() > mtu {
        return Err(Error::protocol("KISS payload exceeds MTU"));
    }
    let mut out = Vec::with_capacity(payload.len() + 3);
    out.push(KISS_FEND);
    out.push(cmd);
    for &b in payload {
        if b == KISS_FEND {
            out.push(KISS_FESC);
            out.push(KISS_TFEND);
        } else if b == KISS_FESC {
            out.push(KISS_FESC);
            out.push(KISS_TFESC);
        } else {
            out.push(b);
        }
    }
    out.push(KISS_FEND);
    Ok(out)
}

pub fn kiss_decode(frame: &[u8], mtu: usize) -> Result<KissFrame> {
    if mtu < 1 {
        return Err(Error::protocol("mtu must be at least 1"));
    }
    if frame.len() < 3 || frame[0] != KISS_FEND || frame[frame.len() - 1] != KISS_FEND {
        return Err(Error::protocol("invalid KISS frame boundaries"));
    }
    let cmd = frame[1];
    let body = &frame[2..frame.len() - 1];
    let mut payload = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        let b = body[i];
        if b == KISS_FEND {
            return Err(Error::protocol("unescaped FEND inside KISS frame"));
        }
        if b == KISS_FESC {
            i += 1;
            if i >= body.len() {
                return Err(Error::protocol("dangling FESC in KISS frame"));
            }
            match body[i] {
                KISS_TFEND => payload.push(KISS_FEND),
                KISS_TFESC => payload.push(KISS_FESC),
                _ => return Err(Error::protocol("invalid KISS escape byte")),
            }
        } else {
            payload.push(b);
        }
        i += 1;
    }
    if cmd == KISS_CMD_DATA && payload.is_empty() {
        return Err(Error::protocol("empty KISS data payload"));
    }
    if payload.len() > mtu {
        return Err(Error::protocol("decoded KISS payload exceeds MTU"));
    }
    Ok(KissFrame { cmd, payload })
}

pub struct KissStreamDecoder {
    mtu: usize,
    in_frame: bool,
    buf: Vec<u8>,
}

impl KissStreamDecoder {
    pub fn new(mtu: usize) -> Result<Self> {
        if mtu < 1 {
            return Err(Error::protocol("mtu must be at least 1"));
        }
        Ok(Self {
            mtu,
            in_frame: false,
            buf: Vec::new(),
        })
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<KissFrame>> {
        let mut frames = Vec::new();
        let max_encoded = (self.mtu * 2) + 4;
        for &byte in chunk {
            if byte == KISS_FEND {
                if self.in_frame && !self.buf.is_empty() {
                    let mut raw = Vec::with_capacity(self.buf.len() + 2);
                    raw.push(KISS_FEND);
                    raw.extend_from_slice(&self.buf);
                    raw.push(KISS_FEND);
                    self.buf.clear();
                    self.in_frame = false;
                    frames.push(kiss_decode(&raw, self.mtu)?);
                } else {
                    self.buf.clear();
                    self.in_frame = true;
                }
            } else if self.in_frame {
                self.buf.push(byte);
                if self.buf.len() > max_encoded {
                    self.buf.clear();
                    self.in_frame = false;
                    return Err(Error::protocol(
                        "KISS stream frame exceeds maximum encoded size",
                    ));
                }
            }
        }
        Ok(frames)
    }
}

pub struct TcpReticulumBridge {
    listener: TcpListener,
    mtu: usize,
}

impl TcpReticulumBridge {
    pub fn bind(addr: &str, mtu: usize) -> Result<Self> {
        let listener = TcpListener::bind(addr)
            .map_err(|e| Error::protocol(format!("tcp bind failed: {e}")))?;
        Ok(Self { listener, mtu })
    }

    pub fn bind_default() -> Result<Self> {
        Self::bind("127.0.0.1:0", MAX_PACKET_BYTES)
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.listener
            .local_addr()
            .map_err(|e| Error::protocol(format!("local_addr failed: {e}")))
    }

    pub fn send_to(&self, addr: SocketAddr, payload: &[u8], timeout: Duration) -> Result<()> {
        let frame = kiss_encode(payload, KISS_CMD_DATA, self.mtu)?;
        let mut stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|e| Error::protocol(format!("tcp connect failed: {e}")))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|e| Error::protocol(format!("set_write_timeout failed: {e}")))?;
        stream
            .write_all(&frame)
            .map_err(|e| Error::protocol(format!("tcp write failed: {e}")))
    }

    pub fn recv(&self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let (mut stream, _) = self
            .listener
            .accept()
            .map_err(|e| Error::protocol(format!("tcp accept failed: {e}")))?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| Error::protocol(format!("set_read_timeout failed: {e}")))?;
        let mut decoder = KissStreamDecoder::new(self.mtu)?;
        let mut buf = [0u8; 2048];
        loop {
            let n = stream
                .read(&mut buf)
                .map_err(|e| Error::protocol(format!("tcp read failed: {e}")))?;
            if n == 0 {
                return Ok(None);
            }
            let frames = decoder.feed(&buf[..n])?;
            if let Some(first) = frames.into_iter().next() {
                return Ok(Some(first.payload));
            }
        }
    }
}

pub struct UdpReticulumBridge {
    socket: UdpSocket,
    mtu: usize,
}

impl UdpReticulumBridge {
    pub fn bind(addr: &str, mtu: usize) -> Result<Self> {
        let socket =
            UdpSocket::bind(addr).map_err(|e| Error::protocol(format!("udp bind failed: {e}")))?;
        Ok(Self { socket, mtu })
    }

    pub fn bind_default() -> Result<Self> {
        Self::bind("127.0.0.1:0", MAX_PACKET_BYTES)
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.socket
            .local_addr()
            .map_err(|e| Error::protocol(format!("local_addr failed: {e}")))
    }

    pub fn send_to(&self, addr: SocketAddr, payload: &[u8]) -> Result<()> {
        let frame = kiss_encode(payload, KISS_CMD_DATA, self.mtu)?;
        self.socket
            .send_to(&frame, addr)
            .map_err(|e| Error::protocol(format!("udp send failed: {e}")))?;
        Ok(())
    }

    pub fn recv(&self, timeout: Duration) -> Result<Option<(Vec<u8>, SocketAddr)>> {
        self.socket
            .set_read_timeout(Some(timeout))
            .map_err(|e| Error::protocol(format!("set_read_timeout failed: {e}")))?;
        let mut buf = [0u8; 4096];
        match self.socket.recv_from(&mut buf) {
            Ok((n, addr)) => {
                let decoded = kiss_decode(&buf[..n], self.mtu)?;
                Ok(Some((decoded.payload, addr)))
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                Ok(None)
            }
            Err(e) => Err(Error::protocol(format!("udp recv failed: {e}"))),
        }
    }
}
