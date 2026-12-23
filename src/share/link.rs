//! One encrypted connection between two computers, set up with WebRTC.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;

/// They only tell us our address as seen from the internet; no pictures or sound go there.
const STUN: [&str; 2] = ["stun.cloudflare.com:3478", "stun.l.google.com:19302"];

/// How the router on the way to the internet treats us; decides whether others can reach us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Nat {
    /// One public port for everyone, which direct connections need.
    Usual,
    /// Another public port for every recipient, so the port we tell others is wrong.
    Strict,
    /// No address server answered.
    Blocked,
    /// Only one address server answered, or the other program is older.
    #[default]
    #[serde(other)]
    Unknown,
}

fn nat(seen: &[SocketAddr]) -> Nat {
    match seen {
        [] => Nat::Blocked,
        [_] => Nat::Unknown,
        [a, rest @ ..] if rest.iter().all(|b| a == b) => Nat::Usual,
        _ => Nat::Strict,
    }
}

pub struct Link {
    pub rtc: Rtc,
    pub nat: Nat,
    socket: UdpSocket,
    local: SocketAddr,
    buf: Vec<u8>,
}

impl Link {
    pub async fn new(bitrate: u32) -> Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
        let local = SocketAddr::new(local_ip()?, socket.local_addr()?.port());
        let mut rtc = config(bitrate).build(Instant::now());
        rtc.add_local_candidate(Candidate::host(local, "udp")?);
        let seen = public_addresses(&socket).await;
        for public in seen.iter().filter(|a| **a != local) {
            rtc.add_local_candidate(Candidate::server_reflexive(*public, local, "udp")?);
        }
        Ok(Self { rtc, nat: nat(&seen), socket, local, buf: vec![0; 2000] })
    }

    /// Sends what is waiting and collects events. Returns when to come back.
    pub async fn flush(&mut self, events: &mut Vec<Event>) -> Result<Instant> {
        loop {
            match self.rtc.poll_output()? {
                Output::Timeout(at) => return Ok(at),
                Output::Transmit(t) => {
                    // A lost packet is sent again by the protocol; an unreachable address is not the end.
                    let _ = self.socket.send_to(&t.contents, t.destination).await;
                }
                Output::Event(e) => events.push(e),
            }
        }
    }

    /// Waits for a packet or for the given time and passes it on.
    pub async fn receive(&mut self, until: Instant) -> Result<()> {
        let got = tokio::time::timeout_at(until.into(), self.socket.recv_from(&mut self.buf)).await;
        let now = Instant::now();
        match got {
            Ok(Ok((n, source))) => {
                // Anything may come to an open port.
                if let Ok(contents) = self.buf[..n].try_into() {
                    let r = Receive { proto: Protocol::Udp, source, destination: self.local, contents };
                    let input = Input::Receive(now, r);
                    if self.rtc.accepts(&input) {
                        self.rtc.handle_input(input)?;
                    }
                }
            }
            // Windows reports here that an earlier packet was not delivered.
            Ok(Err(_)) => self.rtc.handle_input(Input::Timeout(now))?,
            Err(_) => self.rtc.handle_input(Input::Timeout(now))?,
        }
        Ok(())
    }
}

fn config(bitrate: u32) -> RtcConfig {
    RtcConfig::new()
        .clear_codecs()
        .enable_h264(true)
        .enable_opus(true, false)
        .enable_bwe(Some((bitrate as u64).into()))
        // Full pictures take many packets.
        .set_send_buffer_video(4000)
        .set_reordering_size_video(400)
}

/// Address in the local network used to reach the internet. Nothing is sent.
fn local_ip() -> Result<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.connect((Ipv4Addr::new(1, 1, 1, 1), 53))?;
    let ip = s.local_addr()?.ip();
    if ip.is_unspecified() {
        bail!("no network");
    }
    Ok(ip)
}

/// Our address as every server sees it.
async fn public_addresses(socket: &UdpSocket) -> Vec<SocketAddr> {
    let mut seen = Vec::new();
    for server in STUN {
        match tokio::time::timeout(Duration::from_millis(1200), ask(socket, server)).await {
            Ok(Ok(a)) => seen.push(a),
            Ok(Err(error)) => tracing::info!(%server, %error, "No public address"),
            Err(_) => tracing::info!(%server, "The address server does not respond"),
        }
    }
    seen
}

async fn ask(socket: &UdpSocket, server: &str) -> Result<SocketAddr> {
    let to = tokio::net::lookup_host(server).await?.find(SocketAddr::is_ipv4).ok_or_else(|| anyhow!("no address"))?;
    let id: Vec<u8> = (0..2).flat_map(|_| RandomState::new().build_hasher().finish().to_be_bytes()).take(12).collect();
    let mut request = vec![0, 1, 0, 0, 0x21, 0x12, 0xA4, 0x42];
    request.extend(&id);
    socket.send_to(&request, to).await?;
    let mut buf = [0; 600];
    loop {
        let (n, from) = socket.recv_from(&mut buf).await?;
        if from == to {
            if let Some(a) = parse_stun(&buf[..n], &id) {
                return Ok(a);
            }
        }
    }
}

/// Reads the address from a STUN answer to our request.
fn parse_stun(p: &[u8], id: &[u8]) -> Option<SocketAddr> {
    if p.get(..2)? != [1, 1] || p.get(8..20)? != id {
        return None;
    }
    let mut rest = &p[20..];
    while let [a, b, c, d, tail @ ..] = rest {
        let (kind, len) = (u16::from_be_bytes([*a, *b]), u16::from_be_bytes([*c, *d]) as usize);
        let value = tail.get(..len)?;
        if kind == 0x20 && len == 8 && value[1] == 1 {
            let port = u16::from_be_bytes([value[2] ^ 0x21, value[3] ^ 0x12]);
            let ip = Ipv4Addr::new(value[4] ^ 0x21, value[5] ^ 0x12, value[6] ^ 0xA4, value[7] ^ 0x42);
            return Some((ip, port).into());
        }
        rest = tail.get(len.next_multiple_of(4)..)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stun_answers() {
        let id = [7u8; 12];
        let mut p = vec![1, 1, 0, 20, 0x21, 0x12, 0xA4, 0x42];
        p.extend(id);
        p.extend([0x80, 0x22, 0, 3, b'a', b'b', b'c', 0]);
        p.extend([0, 0x20, 0, 8, 0, 1, 0x21 ^ 0x12, 0x12 ^ 0x34, 0x21 ^ 192, 0x12, 0xA4 ^ 2, 0x42 ^ 9]);
        assert_eq!(parse_stun(&p, &id), Some("192.0.2.9:4660".parse().unwrap()));
        assert_eq!(parse_stun(&p, &[8; 12]), None, "an answer to someone else");
        for n in 0..p.len() {
            assert_eq!(parse_stun(&p[..n], &id), None);
        }
    }

    #[test]
    fn routers_are_recognised() {
        let a = |s: &str| s.parse::<SocketAddr>().unwrap();
        let (x, y) = (a("198.51.100.1:4000"), a("198.51.100.1:4001"));
        assert_eq!([nat(&[]), nat(&[x]), nat(&[x, x]), nat(&[x, y])], [Nat::Blocked, Nat::Unknown, Nat::Usual, Nat::Strict]);
        // Newer programs may know more kinds.
        assert_eq!(serde_json::from_str::<Nat>("\"other\"").unwrap(), Nat::Unknown);
    }

    /// How a router treats packets.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Router {
        /// One public port for everything, and answers only from where we wrote.
        Usual,
        /// Another public port for every recipient.
        Strict,
    }

    struct Side {
        rtc: Rtc,
        local: SocketAddr,
        public: SocketAddr,
        router: Router,
        /// Recipients and the public ports used for them.
        ports: Vec<(SocketAddr, SocketAddr)>,
        connected: bool,
    }

    impl Side {
        fn new(n: u8, router: Router, now: Instant) -> Self {
            let local: SocketAddr = format!("192.168.{n}.2:5000{n}").parse().unwrap();
            let public: SocketAddr = format!("198.51.100.{n}:4000{n}").parse().unwrap();
            let mut rtc = config(3_000_000).build(now);
            rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
            rtc.add_local_candidate(Candidate::server_reflexive(public, local, "udp").unwrap());
            Self { rtc, local, public, router, ports: Vec::new(), connected: false }
        }

        /// The address the recipient sees.
        fn leave(&mut self, to: SocketAddr) -> SocketAddr {
            if let Some((_, from)) = self.ports.iter().find(|(t, _)| *t == to) {
                return *from;
            }
            let mut from = self.public;
            if self.router == Router::Strict {
                from.set_port(self.public.port() + 100 + self.ports.len() as u16);
            }
            self.ports.push((to, from));
            from
        }

        fn lets_in(&self, from: SocketAddr, to: SocketAddr) -> bool {
            self.ports.iter().any(|(t, f)| (*t, *f) == (from, to))
        }
    }

    fn connects(first: Router, second: Router) -> bool {
        use str0m::media::{Direction, MediaKind};
        let begin = Instant::now();
        let mut sides = [Side::new(1, first, begin), Side::new(2, second, begin)];
        let mut changes = sides[0].rtc.sdp_api();
        changes.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
        let (offer, pending) = changes.apply().unwrap();
        let offer = str0m::change::SdpOffer::from_sdp_string(&offer.to_sdp_string()).unwrap();
        let answer = sides[1].rtc.sdp_api().accept_offer(offer).unwrap();
        let answer = str0m::change::SdpAnswer::from_sdp_string(&answer.to_sdp_string()).unwrap();
        sides[0].rtc.sdp_api().accept_answer(pending, answer).unwrap();
        for step in 0..1500 {
            let now = begin + Duration::from_millis(step * 10);
            for i in 0..2 {
                sides[i].rtc.handle_input(Input::Timeout(now)).unwrap();
                loop {
                    match sides[i].rtc.poll_output().unwrap() {
                        Output::Timeout(_) => break,
                        Output::Event(e) => sides[i].connected |= matches!(e, Event::Connected),
                        Output::Transmit(t) => {
                            let from = sides[i].leave(t.destination);
                            let other = &mut sides[1 - i];
                            if other.lets_in(from, t.destination) {
                                let r = Receive { proto: Protocol::Udp, source: from, destination: other.local, contents: t.contents[..].try_into().unwrap() };
                                other.rtc.handle_input(Input::Receive(now, r)).unwrap();
                            }
                        }
                    }
                }
            }
            if sides.iter().all(|s| s.connected) {
                println!("{first:?} and {second:?}: connected after {} ms", step * 10);
                return true;
            }
        }
        println!("{first:?} and {second:?}: no connection");
        false
    }

    #[test]
    fn usual_routers_let_the_connection_through() {
        assert!(connects(Router::Usual, Router::Usual));
        // Known limit: here only a server in the middle helps.
        assert!(!connects(Router::Usual, Router::Strict));
        assert!(!connects(Router::Strict, Router::Usual));
    }
}
