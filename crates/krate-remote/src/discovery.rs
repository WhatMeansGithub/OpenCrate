//! Discovery: a player broadcasts `"EAAS" 01 00` to UDP port 11224 every
//! couple of seconds; a computer with a library answers (straight to the
//! player) with its name and where to connect.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use tokio::net::UdpSocket;

use crate::Backend;

/// What a player broadcasts.
const ASK: &[u8] = b"EAAS\x01\x00";
/// What the answer starts with.
const ANSWER: &[u8] = b"EAAS\x01\x01";
/// Seven bytes Engine DJ ends its answer with, the same in every answer
/// seen; their meaning is unknown.
const TAIL: &[u8] = &[0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x5f];

/// UTF-16, big endian, as the names are written.
fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

/// A length (4 bytes) and the bytes.
fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u32).to_be_bytes());
    out.extend(bytes);
}

/// The answer to a player: our id and name, `grpc://<ip>:<port>` and a version.
pub fn answer(id: [u8; 16], name: &str, ip: IpAddr, grpc_port: u16, version: &str) -> Vec<u8> {
    let mut out = ANSWER.to_vec();
    out.extend(id);
    field(&mut out, &utf16(name));
    field(&mut out, format!("grpc://{ip}:{grpc_port}").as_bytes());
    field(&mut out, &utf16(version));
    out.extend(TAIL);
    out
}

/// Which of our addresses the player can reach us on: the one the system
/// would use to send to it.
fn address_towards(player: SocketAddr) -> Option<IpAddr> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect(player).ok()?;
    Some(probe.local_addr().ok()?.ip())
}

pub async fn run<B: Backend>(socket: UdpSocket, backend: Arc<B>, grpc_port: u16) {
    let mut buf = [0u8; 512];
    loop {
        let Ok((n, from)) = socket.recv_from(&mut buf).await else {
            return;
        };
        if &buf[..n] != ASK {
            continue;
        }
        let Some(ip) = address_towards(from) else {
            continue;
        };
        let reply = answer(
            backend.instance_id(),
            &backend.computer_name(),
            ip,
            grpc_port,
            &backend.version(),
        );
        if let Err(e) = socket.send_to(&reply, from).await {
            log::warn!("remote library: couldn't answer {from}: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer Engine DJ 5.1.0 sent (Wireshark, frame 9 of the first
    /// capture), byte for byte, for the same fields.
    #[test]
    fn the_answer_matches_the_captured_one() {
        let id = [
            0xfd, 0xab, 0x19, 0x59, 0x8c, 0x12, 0x43, 0xa1, 0x9b, 0xef, 0xbb, 0x25, 0xcd, 0x3c,
            0x5f, 0xf6,
        ];
        let got = answer(
            id,
            "Dennis\u{2019}s MacBook Pro",
            "192.168.178.60".parse().unwrap(),
            50010,
            "5.1.0.2acfe893c4",
        );
        let hex: String = got.iter().map(|x| format!("{x:02x}")).collect();
        let want = concat!(
            "454141530101",
            "fdab19598c1243a19befbb25cd3c5ff6",
            "00000028",
            // "Dennis’s MacBook Pro" in UTF-16
            "0044",
            "0065",
            "006e",
            "006e",
            "0069",
            "0073",
            "2019",
            "0073",
            "0020",
            "004d",
            "0061",
            "0063",
            "0042",
            "006f",
            "006f",
            "006b",
            "0020",
            "0050",
            "0072",
            "006f",
            "0000001b",
            // "grpc://192.168.178.60:50010"
            "677270633a2f2f3139322e3136382e3137382e36303a3530303130",
            "00000020",
            // "5.1.0.2acfe893c4"
            "0035",
            "002e",
            "0031",
            "002e",
            "0030",
            "002e",
            "0032",
            "0061",
            "0063",
            "0066",
            "0065",
            "0038",
            "0039",
            "0033",
            "0063",
            "0034",
            "01000000",
            "02005f",
        );
        assert_eq!(got.len(), 140);
        assert_eq!(hex, want);
    }
}
