//! App-owned temporary internet endpoint. Media still uses Desklasso's encrypted
//! QUIC protocol; Cloudflare supplies reachability when a public relay is absent.
#[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
mod desktop {
    use crate::signaling::LocalSignalingServer;
    use std::{path::Path, process::Stdio, time::Duration};
    use std::{net::SocketAddr, sync::{Arc, Mutex}};
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        net::{TcpListener, TcpStream},
        process::{Child, Command},
        sync::mpsc,
    };

    pub struct InternetTunnel {
        child: Child,
        /// The signalling behind it; none when it leads to the page for browser guests.
        relay: Option<LocalSignalingServer>,
        reader: tokio::task::JoinHandle<()>,
        pub url: String,
    }

    impl InternetTunnel {
        pub fn alive(&mut self) -> bool {
            matches!(self.child.try_wait(), Ok(None))
        }

        pub fn origin_url(&self) -> Option<&str> {
            self.relay.as_ref().map(|relay| relay.ws_url.as_str())
        }

        pub async fn reachable(&self) -> bool {
            matches!(
                tokio::time::timeout(
                    Duration::from_secs(4),
                    crate::signaling::list_relay_rooms(&self.url)
                )
                .await,
                Ok(Ok(_))
            )
        }

        pub async fn start(directory: &Path) -> Result<Self, String> {
            Self::start_to(directory, None).await
        }

        /// Leads to `page` on this PC, or to signalling of its own.
        async fn start_to(directory: &Path, page: Option<SocketAddr>) -> Result<Self, String> {
            tokio::fs::create_dir_all(directory)
                .await
                .map_err(|e| e.to_string())?;
            tokio::fs::write(
                directory.join("cloudflared-LICENSE"),
                include_bytes!("../resources/cloudflared-LICENSE"),
            )
            .await
            .map_err(|e| e.to_string())?;
            let helper = directory.join(super::HELPER_NAME);
            let embedded: &[u8] = super::HELPER;
            let existing = tokio::fs::read(&helper).await.unwrap_or_default();
            if existing.as_slice() != embedded {
                tokio::fs::write(&helper, embedded)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // Only this user may change or run it.
                tokio::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            match Self::start_attempt(&helper, "auto", page).await {
                Ok(tunnel) => Ok(tunnel),
                Err(first_error) => {
                    tracing::warn!(%first_error, "Retrying public tunnel over HTTP/2");
                    Self::start_attempt(&helper, "http2", page).await
                }
            }
        }

        async fn start_attempt(helper: &Path, protocol: &str, page: Option<SocketAddr>) -> Result<Self, String> {
            let relay = match page {
                Some(_) => None,
                None => Some(LocalSignalingServer::start("127.0.0.1:0").await.map_err(|e| e.to_string())?),
            };
            let target = page.or(relay.as_ref().map(|relay| relay.local_addr)).ok_or("Nothing to lead to")?;
            let mut command = Command::new(helper);
            command
                .args([
                    "tunnel",
                    "--protocol",
                    protocol,
                    "--no-autoupdate",
                    "--url",
                    &format!("http://{target}"),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            #[cfg(target_os = "windows")]
            command.creation_flags(0x08000000);
            let mut child = command
                .spawn()
                .map_err(|e| format!("Internet helper could not start: {e}"))?;
            let stderr = child
                .stderr
                .take()
                .ok_or("Internet helper has no status output")?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            let reader = tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut tx = Some(tx);
                let mut url = None;
                let mut registered = false;
                while let Ok(Some(line)) = lines.next_line().await {
                    registered |= line.contains("Registered tunnel connection");
                    if url.is_none() {
                        url = super::endpoint_from_log(&line);
                    }
                    if registered
                        && let Some(url) = &url
                        && let Some(tx) = tx.take()
                    {
                        let _ = tx.send(url.clone());
                    }
                }
            });
            let result = tokio::time::timeout(Duration::from_secs(45), rx).await;
            let url = match result {
                Ok(Ok(url)) => url,
                _ => {
                    reader.abort();
                    return Err("Internet setup failed. Check internet access or configure a public Desklasso relay.".into());
                }
            };
            // Keep draining helper output so its pipe cannot fill and stall it.
            let tunnel = Self {
                child,
                relay,
                reader,
                url,
            };
            // Give DNS time to publish the new name before the first lookup.
            // A premature lookup can cache a negative result on Windows.
            tokio::time::sleep(Duration::from_secs(10)).await;
            // A printed URL is not readiness: DNS and the edge route may still
            // be propagating. Verify TLS and WebSocket reachability first.
            let mut last_error = String::new();
            tokio::time::timeout(Duration::from_secs(30), async {
                loop {
                    let answer = if page.is_some() {
                        let page = format!("{}/", tunnel.url.replacen("wss:", "https:", 1));
                        reqwest::get(page).await.and_then(reqwest::Response::error_for_status).map(drop).map_err(|e| e.to_string())
                    } else {
                        crate::signaling::list_relay_rooms(&tunnel.url).await.map(drop).map_err(|e| e.to_string())
                    };
                    match answer {
                        Ok(()) => return,
                        Err(error) => {
                            last_error = error;
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    }
                }
            }).await.map_err(|_| format!("Internet address is not reachable yet. Retry setup or use a public relay. {last_error}"))?;
            Ok(tunnel)
        }
    }

    impl Drop for InternetTunnel {
        fn drop(&mut self) {
            let _ = self.child.start_kill();
            self.reader.abort();
        }
    }

    /// The public address of the page for browser guests, open while this session hosts.
    pub struct BrowserDoor {
        tunnel: InternetTunnel,
        guests: mpsc::Sender<TcpStream>,
    }

    pub type SharedDoor = Arc<Mutex<Option<BrowserDoor>>>;

    impl BrowserDoor {
        /// The address of the door that `guests` already has, if it still works.
        pub fn address(shared: &SharedDoor, guests: &mpsc::Sender<TcpStream>) -> Option<String> {
            let mut shared = shared.lock().ok()?;
            let door = shared.as_mut().filter(|door| door.guests.same_channel(guests))?;
            door.tunnel.alive().then(|| door.tunnel.url.replacen("wss:", "https:", 1))
        }

        /// Opens a new address that leads to `guests`, and closes it when hosting ends.
        pub async fn open(shared: &SharedDoor, directory: &Path, guests: mpsc::Sender<TcpStream>) -> Result<String, String> {
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
            let local = listener.local_addr().map_err(|e| e.to_string())?;
            let (to, holder) = (guests.clone(), shared.clone());
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = to.closed() => break,
                        // More than the room takes at once are turned away.
                        accepted = listener.accept() => if let Ok((stream, _)) = accepted { let _ = to.try_send(stream); },
                    }
                }
                if let Ok(mut door) = holder.lock()
                    && door.as_ref().is_some_and(|door| door.guests.same_channel(&to))
                {
                    *door = None;
                }
            });
            let tunnel = InternetTunnel::start_to(directory, Some(local)).await?;
            if guests.is_closed() {
                return Err("Hosting ended before the link was ready.".into());
            }
            let mut slot = shared.lock().map_err(|e| e.to_string())?;
            *slot = Some(BrowserDoor { tunnel, guests: guests.clone() });
            drop(slot);
            Self::address(shared, &guests).ok_or_else(|| "The browser link closed again. Try once more.".into())
        }
    }
}

#[cfg(any(target_os = "windows", all(target_os = "linux", target_arch = "x86_64")))]
pub use desktop::{BrowserDoor, InternetTunnel, SharedDoor};

/// The unmodified Cloudflare helper for this system, checked against a pinned SHA-256 at build time.
#[cfg(target_os = "windows")]
const HELPER: &[u8] = include_bytes!("../resources/cloudflared.exe");
#[cfg(target_os = "windows")]
const HELPER_NAME: &str = "cloudflared-2026.10.7.exe";
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const HELPER: &[u8] = include_bytes!("../resources/cloudflared-linux-amd64");
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const HELPER_NAME: &str = "cloudflared-2026.10.7";

/// Select a configured relay that can carry media before creating a temporary tunnel.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub async fn preferred_public_relay(
    preferred: Option<&str>,
    additional: &[String],
) -> Option<String> {
    let configured = std::env::var("VMAX_PUBLIC_RELAY_URLS")
        .ok()
        .or_else(|| option_env!("VMAX_PUBLIC_RELAY_URLS").map(str::to_owned))
        .unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let endpoints = preferred
        .into_iter()
        .chain(additional.iter().map(String::as_str))
        .chain(configured.split(','))
        .filter_map(|endpoint| crate::signaling::validate_signaling_url(endpoint.trim()).ok())
        .filter(|url| url.scheme() == "wss")
        .map(|url| url.to_string())
        .filter(|endpoint| seen.insert(endpoint.clone()))
        .take(8)
        .collect();
    crate::relay_probe::select(endpoints).await
}

fn endpoint_from_log(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|word| {
        let parsed = url::Url::parse(word).ok()?;
        let host = parsed.host_str()?;
        (parsed.scheme() == "https"
            && host.ends_with(".trycloudflare.com")
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.port().is_none()
            && parsed.path() == "/"
            && parsed.query().is_none()
            && parsed.fragment().is_none())
        .then(|| format!("wss://{host}"))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_accepts_tunnel_origin() {
        assert_eq!(
            super::endpoint_from_log("INF | https://test.trycloudflare.com |"),
            Some("wss://test.trycloudflare.com".into())
        );
        for invalid in [
            "https://trycloudflare.com",
            "https://a.trycloudflare.com.evil.test",
            "http://a.trycloudflare.com",
            "https://a.trycloudflare.com/path",
        ] {
            assert_eq!(super::endpoint_from_log(invalid), None);
        }
    }
}
