//! "Always available" without hosting: a light iroh listener (no capture, no
//! encoder) that starts hosting when one of the account's devices asks, then
//! answers with the fresh invite. The wake link lives only in the account's own
//! Firestore document, like a live invite does.
//!
//! A sleeping PC is woken first (Wake-on-LAN). Its network card only hears that from its own
//! network, so from elsewhere the account's other idle PCs are asked to say it.
//! shortcut: sleep only. After a shutdown the wake link is gone; publish one from the UAC service
//! before sign-in if people want to start a PC that is off.

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use iroh::{
    endpoint::Connection,
    protocol::{AcceptError, ProtocolHandler, Router},
};
use rand::{Rng, distr::Alphanumeric};
use tauri::{AppHandle, Emitter, Manager};

const WAKE_ALPN: &[u8] = b"vmax/wake/1";
const KEY_LEN: usize = 32;
/// Network cards one wake link may name.
const MAX_CARDS: usize = 4;
/// Waking, reconnecting to the network and then answering takes a PC this long at most.
const WAKE_TIMEOUT: Duration = Duration::from_secs(90);
/// Hosting binds an endpoint and opens the capture: allow it time on a slow PC.
const HOST_START_TIMEOUT: Duration = Duration::from_secs(60);

static LISTENER: tokio::sync::Mutex<Option<(Router, String)>> = tokio::sync::Mutex::const_new(None);

#[derive(Debug, Clone)]
struct Wake {
    app: AppHandle,
    key: Arc<str>,
}

impl ProtocolHandler for Wake {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        if let Err(error) = self.answer(&connection).await {
            tracing::debug!(%error, "Wake request refused or failed");
        }
        Ok(())
    }
}

impl Wake {
    async fn answer(&self, connection: &Connection) -> Result<()> {
        let (mut send, mut recv) = tokio::time::timeout(Duration::from_secs(5), connection.accept_bi()).await??;
        let key = tokio::time::timeout(Duration::from_secs(5), recv.read_to_end(KEY_LEN + 6 * MAX_CARDS)).await??;
        let (key, cards) = key.split_at(KEY_LEN.min(key.len()));
        // Constant-time compare: the key is the only thing guarding this listener.
        let expected = self.key.as_bytes();
        let diff = key.iter().zip(expected).fold(0u8, |acc, (a, b)| acc | (a ^ b));
        ensure!(key.len() == expected.len() && diff == 0, "wrong wake key");
        if !cards.is_empty() {
            // Another device asks this one to wake a PC next to it.
            let (cards, rest) = cards.as_chunks::<6>();
            ensure!(rest.is_empty(), "invalid network card");
            wake_cards(cards);
            send.finish()?;
            let _ = tokio::time::timeout(Duration::from_secs(5), connection.closed()).await;
            return Ok(());
        }
        let _ = self.app.emit("vmax://wake-request", ());
        let invite = wait_for_invite(&self.app).await?;
        send.write_all(invite.as_bytes()).await?;
        send.finish()?;
        // Keep the connection until the device has read the invite.
        let _ = tokio::time::timeout(Duration::from_secs(10), connection.closed()).await;
        Ok(())
    }
}

/// The invite of the hosting session the wake request started (or one already waiting).
async fn wait_for_invite(app: &AppHandle) -> Result<String> {
    let deadline = tokio::time::Instant::now() + HOST_START_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if let Ok(snapshot) = crate::commands::get_network_snapshot(app.state()).await
            && snapshot.role == Some(crate::network::SessionRole::Host)
            && snapshot.phase == crate::network::ConnectionPhase::WaitingForPeer
            && let Some(invite) = snapshot.invite_uri
        {
            return Ok(invite);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    bail!("The PC did not start hosting in time")
}

/// The addresses of this PC's own network cards, for its wake link.
fn own_cards() -> Vec<String> {
    let mut cards: Vec<_> = netdev::get_interfaces()
        .iter()
        .filter(|card| crate::stun::looks_physical(card) && !card.ipv4.is_empty())
        .filter_map(|card| card.mac_addr)
        .map(|mac| mac.octets())
        .filter(|mac| *mac != [0; 6])
        .map(|mac| mac.iter().map(|byte| format!("{byte:02x}")).collect())
        .collect();
    cards.truncate(MAX_CARDS);
    cards
}

/// The network cards a wake link names.
fn cards_in(link: &str) -> Vec<[u8; 6]> {
    let Ok(url) = url::Url::parse(link.trim()) else { return Vec::new() };
    let Some((_, cards)) = url.query_pairs().find(|(name, _)| name == "mac") else { return Vec::new() };
    let card = |text: &str| {
        let value = u64::from_str_radix(text, 16).ok().filter(|_| text.len() == 12)?;
        value.to_be_bytes()[2..].try_into().ok()
    };
    cards.split(',').filter_map(card).take(MAX_CARDS).collect()
}

/// Six times 255, then the card's address sixteen times.
fn magic_packet(card: [u8; 6]) -> Vec<u8> {
    [&[255; 6][..], &card.repeat(16)].concat()
}

/// Says "wake up" to these cards on every network this device is in.
fn wake_cards(cards: &[[u8; 6]]) {
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
    let networks: Vec<_> = netdev::get_interfaces().into_iter().flat_map(|card| card.ipv4).collect();
    let own = networks.iter().filter(|net| !net.addr().is_loopback()).map(|net| (net.addr(), net.broadcast()));
    for (from, to) in own.chain([(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST)]) {
        let Ok(socket) = UdpSocket::bind(SocketAddr::new(IpAddr::V4(from), 0)) else { continue };
        if socket.set_broadcast(true).is_err() {
            continue;
        }
        for card in cards {
            let _ = socket.send_to(&magic_packet(*card), (to, 9));
        }
    }
}

/// Asks another idle device of this account to wake the cards on its network.
async fn ask_helper(endpoint: &iroh::Endpoint, link: &str, cards: &[[u8; 6]]) -> Result<()> {
    let (ticket, key) = parse_wake_link(link)?;
    let connection = tokio::time::timeout(Duration::from_secs(10), endpoint.connect(ticket.endpoint_addr().clone(), WAKE_ALPN)).await??;
    let (mut send, mut recv) = connection.open_bi().await?;
    send.write_all(&[key.as_bytes(), cards.as_flattened()].concat()).await?;
    send.finish()?;
    // Versions before Wake-on-LAN refuse the longer request, which is fine.
    let _ = tokio::time::timeout(Duration::from_secs(5), recv.read_to_end(8)).await;
    connection.close(0u32.into(), b"done");
    Ok(())
}

/// (ticket, key) from `vmax://wake?ticket=…&key=…`.
fn parse_wake_link(link: &str) -> Result<(iroh_tickets::endpoint::EndpointTicket, String)> {
    let url = url::Url::parse(link.trim()).context("Invalid wake link")?;
    ensure!(url.scheme() == "vmax" && url.host_str() == Some("wake"), "Not a wake link");
    let field = |name: &str| url.query_pairs().find(|(k, _)| k == name).map(|(_, v)| v.into_owned());
    let key = field("key").filter(|key| key.len() == KEY_LEN).context("Wake link has no key")?;
    let ticket = super::parse_host_ticket(&field("ticket").context("Wake link has no ticket")?)?;
    Ok((ticket, key))
}

/// Starts (or stops) listening for wake requests. Returns the wake link to publish.
#[tauri::command]
pub async fn wake_listen(app: AppHandle, on: bool) -> Result<Option<String>, String> {
    let mut listener = LISTENER.lock().await;
    if !on {
        if let Some((router, _)) = listener.take() {
            let _ = router.shutdown().await;
        }
        return Ok(None);
    }
    if let Some((_, link)) = listener.as_ref() {
        return Ok(Some(link.clone()));
    }
    let endpoint = super::bind_host().await.map_err(|e| e.to_string())?;
    let key: String = rand::rng().sample_iter(Alphanumeric).take(KEY_LEN).map(char::from).collect();
    #[allow(clippy::expect_used)]
    let mut link = url::Url::parse("vmax://wake").expect("static URL");
    link.query_pairs_mut()
        .append_pair("ticket", &super::host_ticket(&endpoint))
        .append_pair("key", &key);
    let cards = own_cards();
    if !cards.is_empty() {
        link.query_pairs_mut().append_pair("mac", &cards.join(","));
    }
    let router = Router::builder(endpoint).accept(WAKE_ALPN, Wake { app, key: key.into() }).spawn();
    let link = link.to_string();
    *listener = Some((router, link.clone()));
    Ok(Some(link))
}

/// Asks an account device to start hosting and returns its invite. `helpers` are the wake links
/// of the account's other devices: one next to a sleeping PC can wake it.
#[tauri::command]
pub async fn wake_device(link: String, helpers: Option<Vec<String>>) -> Result<String, String> {
    async {
        let (ticket, key) = parse_wake_link(&link)?;
        let endpoint = super::bind_client().await?;
        let cards = cards_in(&link);
        let connect = async {
            let deadline = tokio::time::Instant::now() + WAKE_TIMEOUT;
            loop {
                let attempt = tokio::time::timeout(Duration::from_secs(25), endpoint.connect(ticket.endpoint_addr().clone(), WAKE_ALPN)).await;
                match attempt {
                    Ok(Ok(connection)) => return Ok(connection),
                    _ if !cards.is_empty() && tokio::time::Instant::now() < deadline => tokio::time::sleep(Duration::from_secs(1)).await,
                    Ok(Err(error)) => return Err(anyhow::Error::from(error)),
                    Err(_) => bail!("The PC did not answer"),
                }
            }
        };
        let wake = async {
            if cards.is_empty() {
                return std::future::pending().await;
            }
            loop {
                wake_cards(&cards);
                // A PC that is awake has answered by now: leave the others alone.
                tokio::time::sleep(Duration::from_secs(4)).await;
                for helper in helpers.iter().flatten().take(8) {
                    if let Err(error) = ask_helper(&endpoint, helper, &cards).await {
                        tracing::debug!(%error, "A device could not help to wake the PC");
                    }
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        };
        let connection = tokio::select! {
            connection = connect => connection?,
            never = wake => never,
        };
        let (mut send, mut recv) = connection.open_bi().await?;
        send.write_all(key.as_bytes()).await?;
        send.finish()?;
        let invite = tokio::time::timeout(HOST_START_TIMEOUT + Duration::from_secs(10), recv.read_to_end(8192))
            .await
            .context("The PC did not start hosting in time")??;
        connection.close(0u32.into(), b"done");
        endpoint.close().await;
        let invite = String::from_utf8(invite).context("Invalid invite")?;
        ensure!(invite.starts_with("vmax://join"), "The PC answered with an invalid invite");
        Ok(invite)
    }
    .await
    .map_err(|error: anyhow::Error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_tickets::Ticket;

    #[test]
    fn a_wake_link_names_the_cards_to_wake() {
        let link = "vmax://wake?ticket=x&key=y&mac=0a1b2c3d4e5f,nothexnothex,ff,010203040506";
        assert_eq!(cards_in(link), [[0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f], [1, 2, 3, 4, 5, 6]]);
        assert!(cards_in("vmax://wake?ticket=x&key=y").is_empty(), "links of older versions");
        let packet = magic_packet([1, 2, 3, 4, 5, 6]);
        assert_eq!((packet.len(), &packet[..8]), (102, &[255, 255, 255, 255, 255, 255, 1, 2][..]));
    }

    #[test]
    fn wake_links_need_a_key_and_ticket() {
        assert!(parse_wake_link("vmax://join/auto?ticket=x&key=y").is_err());
        assert!(parse_wake_link("vmax://wake?ticket=x").is_err());
        assert!(parse_wake_link(&format!("vmax://wake?ticket=bad&key={}", "k".repeat(KEY_LEN))).is_err());
        assert!(parse_wake_link("vmax://wake?ticket=bad&key=short").is_err());
        let id = iroh::SecretKey::from_bytes(&[7; 32]).public();
        let ticket = iroh_tickets::endpoint::EndpointTicket::new(iroh::EndpointAddr::new(id));
        let link = format!("vmax://wake?ticket={}&key={}", ticket.encode_string(), "k".repeat(KEY_LEN));
        let (parsed, key) = parse_wake_link(&link).expect("valid link");
        assert_eq!((parsed.endpoint_addr().id, key.len()), (id, KEY_LEN));
    }
}
