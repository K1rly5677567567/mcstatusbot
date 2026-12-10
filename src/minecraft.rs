//! Minimal Minecraft Java Edition status protocol implementation.
//!
//! Implements the modern (1.7+) server list ping: VarInt-framed handshake,
//! status request, JSON response and ping/pong latency measurement. SRV records
//! (`_minecraft._tcp.<host>`) are resolved like the Python `mcstatus` library
//! did, so `play.example.com` without an explicit port just works.

use std::net::IpAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::RData;
use serde::Deserialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::{Duration, Instant, timeout};

const DEFAULT_PORT: u16 = 25565;
const PROTOCOL_VERSION: i32 = 47;
const MAX_PACKET_SIZE: i32 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct ServerStatus {
    pub online: u64,
    pub max: Option<u64>,
    pub version: Option<String>,
    pub latency_ms: f64,
    pub description: Option<String>,
    pub players: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    host: String,
    port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SrvRecord {
    priority: u16,
    weight: u16,
    port: u16,
    target: String,
}

pub async fn status(address: &str, max_wait: Duration) -> Result<ServerStatus> {
    let target = timeout(max_wait, resolve(address))
        .await
        .with_context(|| format!("timed out resolving `{address}`"))??;

    timeout(max_wait, query(&target))
        .await
        .with_context(|| format!("timed out talking to {}:{}", target.host, target.port))?
}

async fn resolve(address: &str) -> Result<Target> {
    let (host, explicit_port) = parse_address(address)?;

    if let Some(port) = explicit_port {
        return Ok(Target { host, port });
    }

    if host.parse::<IpAddr>().is_ok() {
        return Ok(Target {
            host,
            port: DEFAULT_PORT,
        });
    }

    match srv_lookup(&host).await {
        Some(record) => Ok(Target {
            host: record.target,
            port: record.port,
        }),
        None => Ok(Target {
            host,
            port: DEFAULT_PORT,
        }),
    }
}

/// Split `host`, `host:port`, `[::1]` and `[::1]:port` into host and port.
pub fn parse_address(address: &str) -> Result<(String, Option<u16>)> {
    let address = address.trim();
    if address.is_empty() {
        bail!("server address is empty");
    }

    if let Some(rest) = address.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .with_context(|| format!("invalid IPv6 address `{address}`"))?;
        let port = match tail.strip_prefix(':') {
            Some(port) => Some(
                port.parse::<u16>()
                    .with_context(|| format!("invalid port in `{address}`"))?,
            ),
            None if tail.is_empty() => None,
            None => bail!("invalid address `{address}`"),
        };
        return Ok((host.to_string(), port));
    }

    match address.matches(':').count() {
        0 => Ok((address.to_string(), None)),
        1 => {
            let (host, port) = address.rsplit_once(':').expect("one colon is present");
            if host.is_empty() {
                bail!("invalid address `{address}`");
            }
            let port = port
                .parse::<u16>()
                .with_context(|| format!("invalid port in `{address}`"))?;
            Ok((host.to_string(), Some(port)))
        }
        // Bare IPv6 literal without brackets.
        _ => Ok((address.to_string(), None)),
    }
}

async fn srv_lookup(host: &str) -> Option<SrvRecord> {
    let resolver = TokioResolver::builder_tokio().ok()?.build().ok()?;
    let query = format!("_minecraft._tcp.{host}");
    let lookup = timeout(Duration::from_secs(3), resolver.srv_lookup(query))
        .await
        .ok()?
        .ok()?;

    let records = lookup
        .answers()
        .iter()
        .filter_map(|record| match &record.data {
            RData::SRV(srv) => Some(SrvRecord {
                priority: srv.priority,
                weight: srv.weight,
                port: srv.port,
                target: srv.target.to_string().trim_end_matches('.').to_string(),
            }),
            _ => None,
        })
        .collect();

    choose_srv(records)
}

fn choose_srv(mut records: Vec<SrvRecord>) -> Option<SrvRecord> {
    records.retain(|record| !record.target.is_empty());
    records.sort_by_key(|record| (record.priority, std::cmp::Reverse(record.weight)));
    records.into_iter().next()
}

async fn query(target: &Target) -> Result<ServerStatus> {
    let mut stream = TcpStream::connect((target.host.as_str(), target.port))
        .await
        .with_context(|| format!("failed to connect to {}:{}", target.host, target.port))?;
    let _ = stream.set_nodelay(true);

    let mut handshake = Vec::new();
    write_varint(&mut handshake, 0);
    write_varint(&mut handshake, PROTOCOL_VERSION);
    write_string(&mut handshake, &target.host);
    handshake.extend_from_slice(&target.port.to_be_bytes());
    write_varint(&mut handshake, 1);
    write_packet(&mut stream, &handshake).await?;

    let status_started = Instant::now();
    write_packet(&mut stream, &[0x00]).await?;

    let response = read_packet(&mut stream).await?;
    let mut cursor = response.as_slice();
    let packet_id = read_varint_from(&mut cursor)?;
    if packet_id != 0 {
        bail!("unexpected status packet id {packet_id}");
    }
    let json = read_string_from(&mut cursor)?;
    let raw: RawStatus =
        serde_json::from_str(&json).context("server returned invalid status JSON")?;
    let status_latency = status_started.elapsed();

    // Some servers close the connection right after the status response; fall
    // back to the status request round-trip time in that case.
    let latency_ms = match ping(&mut stream).await {
        Ok(latency) => latency,
        Err(_) => status_latency.as_secs_f64() * 1000.0,
    };

    Ok(raw.into_status(latency_ms))
}

async fn ping(stream: &mut TcpStream) -> Result<f64> {
    let payload = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock is before the Unix epoch")?
        .as_millis() as i64;

    let mut body = Vec::with_capacity(9);
    write_varint(&mut body, 1);
    body.extend_from_slice(&payload.to_be_bytes());

    let started = Instant::now();
    write_packet(stream, &body).await?;
    let response = read_packet(stream).await?;
    let latency = started.elapsed();

    let mut cursor = response.as_slice();
    let packet_id = read_varint_from(&mut cursor)?;
    if packet_id != 1 {
        bail!("unexpected pong packet id {packet_id}");
    }
    if cursor.len() != 8 {
        bail!("unexpected pong payload length {}", cursor.len());
    }
    let echoed = i64::from_be_bytes(cursor.try_into().expect("8 bytes are present"));
    if echoed != payload {
        bail!("pong payload does not match the ping");
    }

    Ok(latency.as_secs_f64() * 1000.0)
}

async fn write_packet(stream: &mut TcpStream, body: &[u8]) -> Result<()> {
    let mut frame = Vec::with_capacity(body.len() + 5);
    write_varint(&mut frame, body.len() as i32);
    frame.extend_from_slice(body);
    stream
        .write_all(&frame)
        .await
        .context("failed to send a packet")?;
    stream.flush().await.context("failed to flush a packet")
}

async fn read_packet(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let length = read_varint_async(stream).await?;
    if !(0..=MAX_PACKET_SIZE).contains(&length) {
        bail!("invalid packet length {length}");
    }

    let mut buffer = vec![0u8; length as usize];
    stream
        .read_exact(&mut buffer)
        .await
        .context("connection closed while reading a packet")?;
    Ok(buffer)
}

fn write_varint(buffer: &mut Vec<u8>, value: i32) {
    let mut value = value as u32;
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        buffer.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn write_string(buffer: &mut Vec<u8>, value: &str) {
    write_varint(buffer, value.len() as i32);
    buffer.extend_from_slice(value.as_bytes());
}

fn read_varint_from(cursor: &mut &[u8]) -> Result<i32> {
    let mut result = 0u32;

    for shift in (0..35).step_by(7) {
        let (&byte, rest) = cursor.split_first().context("truncated VarInt")?;
        *cursor = rest;
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result as i32);
        }
    }

    bail!("VarInt is too long")
}

async fn read_varint_async(reader: &mut (impl AsyncRead + Unpin)) -> Result<i32> {
    let mut result = 0u32;

    for shift in (0..35).step_by(7) {
        let byte = reader.read_u8().await.context("truncated VarInt")?;
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result as i32);
        }
    }

    bail!("VarInt is too long")
}

fn read_string_from(cursor: &mut &[u8]) -> Result<String> {
    let length = read_varint_from(cursor)?;
    if length < 0 {
        bail!("negative string length {length}");
    }
    let length = length as usize;
    if cursor.len() < length {
        bail!("truncated string");
    }
    let (bytes, rest) = cursor.split_at(length);
    *cursor = rest;
    String::from_utf8(bytes.to_vec()).context("string is not valid UTF-8")
}

#[derive(Debug, Deserialize)]
struct RawStatus {
    #[serde(default)]
    version: Option<RawVersion>,
    #[serde(default)]
    players: Option<RawPlayers>,
    #[serde(default)]
    description: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct RawVersion {
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawPlayers {
    #[serde(default)]
    online: Option<u64>,
    #[serde(default)]
    max: Option<u64>,
    #[serde(default)]
    sample: Option<Vec<RawPlayer>>,
}

#[derive(Debug, Deserialize)]
struct RawPlayer {
    name: String,
}

impl RawStatus {
    fn into_status(self, latency_ms: f64) -> ServerStatus {
        let players: Vec<String> = self
            .players
            .as_ref()
            .and_then(|players| players.sample.as_ref())
            .map(|sample| sample.iter().map(|player| player.name.clone()).collect())
            .unwrap_or_default();

        ServerStatus {
            online: self
                .players
                .as_ref()
                .and_then(|players| players.online)
                .unwrap_or(players.len() as u64),
            max: self.players.as_ref().and_then(|players| players.max),
            version: self.version.and_then(|version| version.name),
            latency_ms,
            description: self
                .description
                .as_ref()
                .map(flatten_description)
                .filter(|text| !text.is_empty()),
            players,
        }
    }
}

/// Flatten a Minecraft chat component (string, object with `text`/`extra`, or
/// an array of components) into plain text and drop legacy `§x` color codes.
pub fn flatten_description(value: &Value) -> String {
    let mut text = String::new();
    flatten_into(value, &mut text);
    strip_section_codes(&text).trim().to_string()
}

fn flatten_into(value: &Value, out: &mut String) {
    match value {
        Value::String(text) => out.push_str(text),
        Value::Array(items) => {
            for item in items {
                flatten_into(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(text) = map.get("text").and_then(Value::as_str) {
                out.push_str(text);
            } else if let Some(translate) = map.get("translate").and_then(Value::as_str) {
                out.push_str(translate);
            }
            if let Some(extra) = map.get("extra") {
                flatten_into(extra, out);
            }
        }
        _ => {}
    }
}

fn strip_section_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();

    while let Some(ch) = chars.next() {
        if ch == '§' {
            chars.next();
        } else {
            out.push(ch);
        }
    }

    out
}

pub fn stats_message(status: &ServerStatus) -> String {
    let mut message = match status.max {
        Some(max) => format!("😛 Currently {}/{} player(s) online\n", status.online, max),
        None => format!("😛 Currently {} player(s) online\n", status.online),
    };
    message.push_str(&format!("😢 Latency: {:.1} ms\n", status.latency_ms));
    message.push_str(&format!(
        "😍 Version: {}\n",
        status.version.as_deref().unwrap_or("unknown")
    ));
    message.push_str(&format!(
        "❤️ Description: {}\n",
        status.description.as_deref().unwrap_or("n/a")
    ));

    if status.players.is_empty() {
        message.push_str("😭 Player list unavailable");
    } else {
        message.push_str(&format!("😘 Online players: {}", status.players.join(", ")));
    }

    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::net::TcpListener;

    #[test]
    fn parses_plain_and_port_addresses() {
        assert_eq!(
            parse_address("play.example.com").unwrap(),
            ("play.example.com".to_string(), None)
        );
        assert_eq!(
            parse_address("play.example.com:25566").unwrap(),
            ("play.example.com".to_string(), Some(25566))
        );
        assert_eq!(
            parse_address("  localhost:1234 ").unwrap(),
            ("localhost".to_string(), Some(1234))
        );
    }

    #[test]
    fn parses_ipv6_addresses() {
        assert_eq!(
            parse_address("[::1]:25565").unwrap(),
            ("::1".to_string(), Some(25565))
        );
        assert_eq!(parse_address("[::1]").unwrap(), ("::1".to_string(), None));
        assert_eq!(parse_address("::1").unwrap(), ("::1".to_string(), None));
    }

    #[test]
    fn rejects_bad_addresses() {
        assert!(parse_address("").is_err());
        assert!(parse_address("host:not-a-port").is_err());
        assert!(parse_address("[::1").is_err());
    }

    #[test]
    fn chooses_best_srv_record() {
        let records = vec![
            SrvRecord {
                priority: 5,
                weight: 1,
                port: 25566,
                target: "backup.example.com".to_string(),
            },
            SrvRecord {
                priority: 0,
                weight: 1,
                port: 25565,
                target: "primary.example.com".to_string(),
            },
        ];
        let chosen = choose_srv(records).unwrap();
        assert_eq!(chosen.target, "primary.example.com");
        assert_eq!(chosen.port, 25565);
    }

    #[test]
    fn prefers_higher_weight_on_equal_priority() {
        let records = vec![
            SrvRecord {
                priority: 0,
                weight: 1,
                port: 1,
                target: "light.example.com".to_string(),
            },
            SrvRecord {
                priority: 0,
                weight: 10,
                port: 2,
                target: "heavy.example.com".to_string(),
            },
        ];
        assert_eq!(choose_srv(records).unwrap().target, "heavy.example.com");
    }

    #[test]
    fn varint_round_trip() {
        for value in [0, 1, 127, 128, 255, 25565, 2_097_151, i32::MAX] {
            let mut buffer = Vec::new();
            write_varint(&mut buffer, value);
            let mut cursor = buffer.as_slice();
            assert_eq!(read_varint_from(&mut cursor).unwrap(), value);
            assert!(cursor.is_empty());
        }
    }

    #[test]
    fn reads_and_writes_strings() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "localhost");
        let mut cursor = buffer.as_slice();
        assert_eq!(read_string_from(&mut cursor).unwrap(), "localhost");
        assert!(cursor.is_empty());
    }

    #[test]
    fn flattens_chat_components() {
        assert_eq!(flatten_description(&json!("Hello")), "Hello");
        assert_eq!(
            flatten_description(&json!({
                "text": "§aHello ",
                "extra": ["§bworld", {"text": "!"}]
            })),
            "Hello world!"
        );
        assert_eq!(
            flatten_description(&json!([
                {"text": "A"},
                {"text": "B", "extra": [{"text": "C"}]}
            ])),
            "ABC"
        );
    }

    #[test]
    fn formats_stats_message() {
        let status = ServerStatus {
            online: 2,
            max: Some(20),
            version: Some("1.21.4".to_string()),
            latency_ms: 12.34,
            description: Some("Hello world".to_string()),
            players: vec!["Notch".to_string(), "Herobrine".to_string()],
        };
        let message = stats_message(&status);
        assert!(message.contains("Currently 2/20 player(s) online"));
        assert!(message.contains("Latency: 12.3 ms"));
        assert!(message.contains("Version: 1.21.4"));
        assert!(message.contains("Description: Hello world"));
        assert!(message.contains("Online players: Notch, Herobrine"));
    }

    #[tokio::test]
    async fn speaks_the_status_protocol() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();

            // Handshake packet.
            let length = read_varint_async(&mut socket).await.unwrap();
            let mut handshake = vec![0u8; length as usize];
            socket.read_exact(&mut handshake).await.unwrap();

            // Status request.
            let length = read_varint_async(&mut socket).await.unwrap();
            let mut request = vec![0u8; length as usize];
            socket.read_exact(&mut request).await.unwrap();
            assert_eq!(request, [0x00]);

            let body = json!({
                "version": {"name": "1.21.4", "protocol": 769},
                "players": {
                    "online": 2,
                    "max": 20,
                    "sample": [{"name": "Notch"}, {"name": "Herobrine"}]
                },
                "description": {"text": "§aHello ", "extra": ["§bworld"]}
            })
            .to_string();

            let mut payload = Vec::new();
            write_varint(&mut payload, 0);
            write_string(&mut payload, &body);
            let mut frame = Vec::new();
            write_varint(&mut frame, payload.len() as i32);
            frame.extend_from_slice(&payload);
            socket.write_all(&frame).await.unwrap();

            // Ping -> pong echo.
            let length = read_varint_async(&mut socket).await.unwrap();
            let mut ping = vec![0u8; length as usize];
            socket.read_exact(&mut ping).await.unwrap();
            let mut frame = Vec::new();
            write_varint(&mut frame, ping.len() as i32);
            frame.extend_from_slice(&ping);
            socket.write_all(&frame).await.unwrap();
        });

        let status = status(
            &format!("127.0.0.1:{}", address.port()),
            Duration::from_secs(2),
        )
        .await
        .unwrap();

        assert_eq!(status.online, 2);
        assert_eq!(status.max, Some(20));
        assert_eq!(status.version.as_deref(), Some("1.21.4"));
        assert_eq!(status.description.as_deref(), Some("Hello world"));
        assert_eq!(status.players, ["Notch", "Herobrine"]);
        assert!(status.latency_ms >= 0.0);

        server.await.unwrap();
    }
}
