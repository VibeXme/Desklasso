//! Iroh endpoint and invitation setup for the Desklasso session transport.

pub(crate) mod hybrid;
pub(crate) mod regional;
pub(crate) mod regional_wire;
pub(crate) mod host;
pub(crate) mod steady;
pub(crate) mod wake;

use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result};
use iroh::{Endpoint, endpoint::{QuicTransportConfig, presets}};
use iroh_tickets::{Ticket, endpoint::EndpointTicket};

pub(crate) const STREAM_ALPN: &[u8] = b"vmax/stream/1";
// The invite carries the relay address; without it the invite only works on the same network.
const HOST_RELAY_READY_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) async fn bind_host() -> Result<Endpoint> {
    let endpoint = bind_client().await?;
    // Iroh's online future waits for a home relay, which is unnecessary on LAN.
    if tokio::time::timeout(HOST_RELAY_READY_TIMEOUT, endpoint.online())
        .await
        .is_err()
    {
        tracing::debug!("Iroh home relay still pending; local endpoint is bound");
    }
    endpoint.set_alpns(vec![STREAM_ALPN.to_vec()]);
    Ok(endpoint)
}

/// The stream's sound and voices go over this connection, see `RawLink::sound`.
pub(crate) fn builder() -> iroh::endpoint::Builder {
    let transport = QuicTransportConfig::builder().congestion_controller_factory(Arc::new(steady::Steady)).build();
    Endpoint::builder(presets::N0).transport_config(transport)
}

/// Ready to dial at once: the host's ticket carries the host's own relay.
pub(crate) async fn bind_client() -> Result<Endpoint> {
    builder().bind()
        .await
        .context("Could not bind the Desklasso Iroh endpoint")
}

pub(crate) fn host_ticket(endpoint: &Endpoint) -> String {
    EndpointTicket::new(endpoint.addr()).encode_string()
}

pub(crate) fn parse_host_ticket(invite: &str) -> Result<EndpointTicket> {
    invite
        .trim()
        .parse()
        .context("Invalid Desklasso endpoint ticket")
}
