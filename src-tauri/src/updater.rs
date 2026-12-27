//! Keeps Desklasso up to date from its own GitHub releases.
//!
//! Every download is checked against the SHA-256 GitHub publishes for the file. Windows and
//! the AppImage are one file, so they swap it themselves for the next start. Android and the
//! deb and rpm packages belong to the system, which installs the update once the person agrees.
// shortcut: trusts HTTPS and the GitHub account, like a manual download; add a release
// signature (or Authenticode) to survive a stolen GitHub account.

use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tauri::{AppHandle, State};
use tokio::sync::Mutex;

use crate::commands::AppState;

const LATEST: &str = "https://api.github.com/repos/VibeXme/Desklasso/releases/latest";
const DOWNLOADS: &str = "https://github.com/VibeXme/Desklasso/releases/download/";
const RELEASES: &str = "https://github.com/VibeXme/Desklasso/releases/";
const MAX_BYTES: usize = 500 * 1024 * 1024;
/// A download that breaks off picks up where it stopped, this many times in all.
const DOWNLOAD_TRIES: usize = 4;
/// Cloudflare's and Google's DNS over HTTPS, by address, so finding them needs no DNS.
const ENCRYPTED_DNS: [&str; 2] = ["https://1.1.1.1/dns-query", "https://8.8.8.8/resolve"];

#[derive(Debug, Clone, Serialize)]
pub struct Update {
    version: String,
    /// The new version is in place and starts after a restart.
    ready: bool,
    /// `install_update` can install it; the system asks the person first.
    installable: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    /// 0 when only the release page was reachable, which shows no exact size.
    size: usize,
    digest: Option<String>,
    browser_download_url: String,
}

/// The update already swapped in during this run, and the program to start for it.
static INSTALLED: Mutex<Option<(Update, PathBuf)>> = Mutex::const_new(None);
/// Avoid repeating a desktop notification for the same version across 6-hour checks.
static NOTIFIED_VERSION: Mutex<Option<String>> = Mutex::const_new(None);

async fn notify_update(app: &AppHandle, update: &Update) {
    let mut notified = NOTIFIED_VERSION.lock().await;
    if notified.as_deref() == Some(update.version.as_str()) {
        return;
    }
    *notified = Some(update.version.clone());
    #[cfg(desktop)]
    {
        use tauri_plugin_notification::NotificationExt;
        let (title, body) = if update.ready {
            (
                format!("Desklasso {} is ready", update.version),
                "Restart Desklasso when you aren't streaming to finish updating.".to_owned(),
            )
        } else {
            (
                format!("Desklasso {} is available", update.version),
                "Open Desklasso when you're free to install the update.".to_owned(),
            )
        };
        let _ = app.notification().builder().title(title).body(body).show();
    }
    #[cfg(not(desktop))]
    let _ = app;
}

fn newer(tag: &str, current: &Version) -> Option<Version> {
    Version::parse(tag.trim_start_matches('v')).ok().filter(|latest| latest > current)
}

fn verify(asset: &Asset, bytes: &[u8]) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let expected = asset.digest.as_deref().and_then(|digest| digest.strip_prefix("sha256:"));
    let actual = format!("{:x}", Sha256::digest(bytes));
    if (asset.size == 0 || bytes.len() == asset.size) && expected.is_some_and(|expected| expected.eq_ignore_ascii_case(&actual)) {
        Ok(())
    } else {
        Err("The downloaded update is damaged or was changed, so it was not used.".into())
    }
}

/// Windows lets a running program be renamed but not overwritten, so the old one steps aside.
fn swap_in(program: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let (new, old) = (program.with_extension("desklasso-new"), program.with_extension("desklasso-old"));
    std::fs::write(&new, bytes)?;
    // Keeps an AppImage executable.
    #[cfg(unix)]
    std::fs::set_permissions(&new, std::fs::metadata(program)?.permissions())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old)?;
    std::fs::rename(&new, program).inspect_err(|_| {
        let _ = std::fs::rename(&old, program);
    })
}

/// The release file this copy of Desklasso came from, and the program to swap when that is enough.
fn package(app: &AppHandle) -> Option<(&'static str, Option<PathBuf>)> {
    let _ = app;
    if cfg!(debug_assertions) {
        return None;
    }
    #[cfg(windows)]
    {
        let program = std::env::current_exe().ok()?;
        // The setup moves a copy out of the old VmaX folder, so that copy updates through it once.
        return Some(if old_install(&program) { ("Desklasso-Setup.exe", None) } else { ("Desklasso.exe", Some(program)) });
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    return Some(("Desklasso-Android-arm64.apk", None));
    #[cfg(all(target_os = "android", target_arch = "x86_64"))]
    return Some(("Desklasso-Chromebook.apk", None));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use tauri::{Manager, utils::{config::BundleType, platform::bundle_type}};
        match bundle_type()? {
            BundleType::AppImage => Some(("Desklasso-Linux-x86_64.AppImage", Some(app.env().appimage?.into()))),
            // The Arch package (PKGBUILD) reuses the .deb but has no apt to install an update with.
            BundleType::Deb if !Path::new("/usr/bin/apt-get").exists() => None,
            BundleType::Deb => Some(("Desklasso-Linux-amd64.deb", None)),
            BundleType::Rpm => Some(("Desklasso-Linux-x86_64.rpm", None)),
            _ => None,
        }
    }
    #[cfg(not(any(
        windows,
        all(target_os = "android", any(target_arch = "aarch64", target_arch = "x86_64")),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    None
}

/// A copy that a setup from before 8.2 put in the folder VmaX. Windows shows that path in its
/// firewall prompt. A downloaded program on its own has no Uninstall.exe beside it and stays, and
/// so does a copy in a folder the person chose.
#[cfg(any(windows, test))]
fn old_install(program: &Path) -> bool {
    program.parent().and_then(Path::file_name).is_some_and(|folder| folder.eq_ignore_ascii_case("VmaX"))
        && program.with_file_name("Uninstall.exe").exists()
}

/// Runs the new setup quietly. It closes this copy, moves it to the Desklasso folder and opens it there.
#[cfg(windows)]
async fn install_package(window: &tauri::WebviewWindow, file: &Path) -> Result<(), String> {
    use tauri::Manager;
    // Out of the update folder, which is emptied as soon as this returns.
    let setup = std::env::temp_dir().join("Desklasso-Setup.exe");
    std::fs::copy(file, &setup).map_err(|error| format!("Could not save the update: {error}"))?;
    std::process::Command::new(&setup)
        .args(["/S", "/relaunch"])
        .spawn()
        .map_err(|error| format!("Could not start the update: {error}"))?;
    window.app_handle().exit(0);
    Ok(())
}

/// Installs a deb or rpm as administrator, after the system's password prompt.
#[cfg(target_os = "linux")]
async fn install_package(_: &tauri::WebviewWindow, file: &Path) -> Result<(), String> {
    // apt and dnf also fetch libraries a new version needs; plain rpm refuses when one is missing.
    let installer: &[&str] = if file.extension().is_some_and(|kind| kind == "deb") {
        &["apt-get", "install", "-y"]
    } else if Path::new("/usr/bin/dnf").exists() {
        &["dnf", "install", "-y"]
    } else {
        &["rpm", "-U"]
    };
    let output = tokio::process::Command::new("pkexec").args(installer).arg(file).output().await
        .map_err(|error| format!("Could not ask for permission (pkexec): {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    // pkexec's own codes: dismissed, or not allowed.
    if matches!(output.status.code(), Some(126 | 127)) {
        return Err("The update was not installed. Approve the system's password prompt and try again.".into());
    }
    let log = String::from_utf8_lossy(&output.stderr);
    let reason = log.lines().rfind(|line| !line.trim().is_empty()).unwrap_or("no reason given");
    Err(format!("The system could not install the update: {reason}"))
}

/// Hands the APK to Android's installer and waits for its answer. Android closes Desklasso on success.
#[cfg(target_os = "android")]
async fn install_package(window: &tauri::WebviewWindow, file: &Path) -> Result<(), String> {
    use jni::objects::{JString, JValue};
    let updater = crate::android_jni::app_class(window, "com.vmax.app.VmaxUpdater").await?;
    let file = file.to_string_lossy().into_owned();
    // Waits for the person, so it must stay off Android's main thread and the async workers.
    let answer = tokio::task::spawn_blocking(move || updater.call(|env, class| {
        let file = env.new_string(file)?;
        let answer = env
            .call_static_method(
                class,
                "install",
                "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(updater.activity.as_obj()), JValue::Object(&file)],
            )?
            .l()?;
        Ok(String::from(env.get_string(&JString::from(answer))?))
    })).await.map_err(|error| error.to_string())??;
    if answer.is_empty() { Ok(()) } else { Err(answer) }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
async fn install_package(_: &tauri::WebviewWindow, _: &Path) -> Result<(), String> {
    Err("Desklasso updates itself here.".into())
}

/// GitHub's API answers 60 requests an hour per address, which people sharing a mobile
/// network's address run out of. The release page has no such limit and shows the same digests.
async fn latest(clients: &Clients) -> Result<Release, String> {
    match latest_with(&clients.system).await {
        Ok(release) => Ok(release),
        Err(error) => latest_with(&clients.encrypted_dns).await.map_err(|_| error),
    }
}

async fn latest_with(client: &reqwest::Client) -> Result<Release, String> {
    let api = async {
        client.get(LATEST).timeout(Duration::from_secs(20)).send().await
            .and_then(reqwest::Response::error_for_status).map_err(|error| describe(&error))?
            .json().await.map_err(|error| describe(&error))
    };
    match api.await {
        Ok(release) => Ok(release),
        Err(error) => from_release_page(client).await.map_err(|_| error),
    }
}

async fn from_release_page(client: &reqwest::Client) -> Result<Release, String> {
    let get = |url: String| async move {
        client.get(url).timeout(Duration::from_secs(20)).send().await
            .and_then(reqwest::Response::error_for_status).map_err(|error| describe(&error))
    };
    // releases/latest redirects to releases/tag/<tag>.
    let page = get(format!("{RELEASES}latest")).await?;
    let tag = page.url().path().rsplit_once("/tag/").map(|(_, tag)| tag.to_owned())
        .filter(|tag| !tag.is_empty() && !tag.contains(['/', '?']))
        .ok_or("The release page has no version.")?;
    let html = get(format!("{RELEASES}expanded_assets/{tag}")).await?.text().await.map_err(|error| error.to_string())?;
    Ok(Release { assets: page_assets(&tag, &html), tag_name: tag })
}

/// Files and their SHA-256 digests from the release page's asset list.
fn page_assets(tag: &str, html: &str) -> Vec<Asset> {
    html.split("Copy to clipboard digest for ").skip(1).filter_map(|rest| {
        let (name, rest) = rest.split_once('"')?;
        let digest = rest.split_once("value=\"")?.1.split_once('"')?.0;
        let valid = name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
            && digest.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64);
        valid.then(|| Asset {
            name: name.to_owned(),
            size: 0,
            digest: Some(digest.to_owned()),
            browser_download_url: format!("{DOWNLOADS}{tag}/{name}"),
        })
    }).collect()
}

/// A viewer is watching or joining. A host that only waits for viewers (Always available
/// keeps one waiting all day) still updates, or it would never get one.
async fn streaming(state: &AppState) -> bool {
    if state.active_tx.lock().await.is_none() {
        return false;
    }
    let Some(telemetry) = state.telemetry.lock().await.clone() else { return true };
    let snapshot = telemetry.lock().await;
    !only_waiting(snapshot.role, snapshot.phase)
}

fn only_waiting(role: Option<crate::network::SessionRole>, phase: crate::network::ConnectionPhase) -> bool {
    use crate::network::{ConnectionPhase, SessionRole};
    role == Some(SessionRole::Host) && phase == ConnectionPhase::WaitingForPeer
}

fn our_download(url: &str) -> bool {
    url.starts_with(DOWNLOADS)
}

/// Stops as soon as a viewer joins: streaming needs the bandwidth. A download that fails or
/// breaks off tries again with encrypted DNS and picks up where it stopped.
async fn download(clients: &Clients, asset: &Asset, state: Option<&AppState>) -> Result<Vec<u8>, String> {
    if !our_download(&asset.browser_download_url) || asset.size > MAX_BYTES {
        return Err("The update has an unexpected address or size.".into());
    }
    let limit = if asset.size == 0 { MAX_BYTES } else { asset.size };
    let mut bytes = Vec::with_capacity(asset.size);
    let mut failure = String::new();
    for attempt in 0..DOWNLOAD_TRIES {
        let client = if attempt == 0 { &clients.system } else { &clients.encrypted_dns };
        match download_part(client, asset, state, &mut bytes, limit).await {
            Ok(()) => {
                verify(asset, &bytes)?;
                return Ok(bytes);
            }
            Err(Stop::Waits(reason)) => return Err(reason),
            Err(Stop::Failed(reason)) => {
                tracing::warn!(attempt, received = bytes.len(), %reason, "update download failed");
                failure = reason;
            }
        }
    }
    Err(format!("Could not download the update. {failure}"))
}

enum Stop {
    /// Not worth another try.
    Waits(String),
    Failed(String),
}

/// Adds to `bytes` until the file is complete. Asks only for the missing part, and starts
/// again when the server sends the whole file instead.
async fn download_part(
    client: &reqwest::Client,
    asset: &Asset,
    state: Option<&AppState>,
    bytes: &mut Vec<u8>,
    limit: usize,
) -> Result<(), Stop> {
    let mut request = client.get(&asset.browser_download_url);
    if !bytes.is_empty() {
        request = request.header(reqwest::header::RANGE, format!("bytes={}-", bytes.len()));
    }
    let mut response = request.send().await
        .and_then(reqwest::Response::error_for_status).map_err(|error| Stop::Failed(describe(&error)))?;
    if response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        bytes.clear();
    }
    while let Some(chunk) = response.chunk().await.map_err(|error| Stop::Failed(describe(&error)))? {
        if let Some(state) = state && streaming(state).await {
            return Err(Stop::Waits("A session started, so the update waits.".into()));
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > limit {
            break;
        }
    }
    if asset.size != 0 && bytes.len() < asset.size {
        return Err(Stop::Failed(format!("The download stopped after {} of {} bytes.", bytes.len(), asset.size)));
    }
    Ok(())
}

/// reqwest's own message ("error sending request for url (...)") hides why. This names the
/// server and the reason underneath, like a DNS failure, a reset or a timeout.
fn describe(error: &reqwest::Error) -> String {
    let host = error.url().and_then(|url| url.host_str()).unwrap_or("the update server").to_owned();
    let mut reasons: Vec<String> = Vec::new();
    let mut source = std::error::Error::source(error);
    while let Some(inner) = source {
        let reason = inner.to_string();
        if !reasons.iter().any(|known| known.contains(&reason)) {
            reasons.push(reason);
        }
        source = inner.source();
    }
    if error.is_timeout() && reasons.is_empty() {
        reasons.push("it took too long".into());
    }
    match error.status() {
        Some(status) => format!("{host} answered {status}."),
        None if reasons.is_empty() => format!("Could not reach {host}: {error}."),
        None => format!("Could not reach {host}: {}.", reasons.join(": ")),
    }
}

/// One client that asks the system's DNS and one that asks encrypted DNS. Some mobile networks
/// (several in India) answer the system's DNS for GitHub's download server with no address or
/// with their own, while the phone's browser, which uses encrypted DNS, still gets through.
struct Clients {
    system: reqwest::Client,
    encrypted_dns: reqwest::Client,
}

fn builder() -> reqwest::ClientBuilder {
    crate::turn_relay::https()
        .user_agent("Desklasso")
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
}

fn clients() -> Result<Clients, String> {
    let dns = crate::turn_relay::https().https_only(true).build().map_err(|error| error.to_string())?;
    Ok(Clients {
        system: builder().build().map_err(|error| error.to_string())?,
        encrypted_dns: builder()
            .dns_resolver(Arc::new(EncryptedDns { client: dns }))
            .build()
            .map_err(|error| error.to_string())?,
    })
}

struct EncryptedDns {
    client: reqwest::Client,
}

impl reqwest::dns::Resolve for EncryptedDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let client = self.client.clone();
        let name = name.as_str().to_owned();
        Box::pin(async move {
            if let Some(found) = ask_encrypted_dns(&client, &name).await {
                return Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs);
            }
            // Encrypted DNS is blocked too: the system's answer is all there is.
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 443)).await?.collect();
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

#[derive(Deserialize)]
struct DnsAnswer {
    #[serde(rename = "Answer", default)]
    answer: Vec<DnsRecord>,
}

#[derive(Deserialize)]
struct DnsRecord {
    #[serde(rename = "type")]
    kind: u16,
    data: String,
}

async fn ask_encrypted_dns(client: &reqwest::Client, name: &str) -> Option<Vec<SocketAddr>> {
    let ask = |server: &str, kind: &str| {
        #[allow(clippy::expect_used)]
        let mut url = url::Url::parse(server).expect("a fixed address");
        url.query_pairs_mut().append_pair("name", name).append_pair("type", kind);
        async move {
            client.get(url).header(reqwest::header::ACCEPT, "application/dns-json")
                .timeout(Duration::from_secs(5)).send().await.ok()?
                .error_for_status().ok()?.json::<DnsAnswer>().await.ok()
        }
    };
    for server in ENCRYPTED_DNS {
        let (v4, v6) = tokio::join!(ask(server, "A"), ask(server, "AAAA"));
        let found = addresses(v4.into_iter().chain(v6));
        if !found.is_empty() {
            return Some(found);
        }
    }
    None
}

/// The usable addresses in DNS answers. The URL's port replaces the one set here.
fn addresses(answers: impl Iterator<Item = DnsAnswer>) -> Vec<SocketAddr> {
    answers
        .flat_map(|answer| answer.answer)
        .filter(|record| matches!(record.kind, 1 | 28))
        .filter_map(|record| record.data.parse::<IpAddr>().ok())
        .filter(public)
        .map(|ip| SocketAddr::new(ip, 443))
        .collect()
}

/// Leaves out answers that point nowhere useful, as a blocking network's DNS might give.
fn public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            let shared = first == 100 && second & 0xc0 == 64;
            !(ip.is_unspecified() || ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_broadcast() || shared)
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            !(ip.is_unspecified() || ip.is_loopback() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80)
        }
    }
}

/// Looks for a newer release and puts it in place where that needs no one's approval.
/// None when up to date.
#[tauri::command]
pub async fn check_for_update(app: AppHandle, state: State<'_, AppState>) -> Result<Option<Update>, String> {
    let mut installed = INSTALLED.lock().await;
    if let Some((update, _)) = installed.as_ref() {
        return Ok(Some(update.clone()));
    }
    let package = package(&app);
    if let Some((_, Some(program))) = &package {
        // The last two were left by versions up to 8.1.
        for old in [program.with_extension("desklasso-old"), program.with_extension("vmax-old"), program.with_file_name("VmaX.vmax-old")] {
            let _ = std::fs::remove_file(old);
        }
    }
    let clients = clients()?;
    let release = latest(&clients).await?;
    let Some(version) = newer(&release.tag_name, &app.package_info().version) else {
        return Ok(None);
    };
    let mut update = Update { version: version.to_string(), ready: false, installable: false };
    if let Some((name, program)) = package
        && let Some(asset) = release.assets.iter().find(|asset| asset.name == name)
    {
        let Some(program) = program else {
            update.installable = true;
            notify_update(&app, &update).await;
            return Ok(Some(update));
        };
        let bytes = download(&clients, asset, Some(state.inner())).await?;
        match swap_in(&program, &bytes) {
            Ok(()) => {
                update.ready = true;
                *installed = Some((update.clone(), program));
            }
            // A read-only folder: the UI offers the download page instead.
            Err(error) => tracing::warn!(%error, "could not replace Desklasso with the update"),
        }
    }
    notify_update(&app, &update).await;
    Ok(Some(update))
}

/// Downloads the newest package and lets the system install it (Android, deb, rpm).
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Update, String> {
    use tauri::Manager;
    let mut installed = INSTALLED.lock().await;
    if let Some((update, _)) = installed.as_ref() {
        return Ok(update.clone());
    }
    let Some((name, None)) = package(&app) else {
        return Err("Download this update from the Desklasso website.".into());
    };
    // Read before installing: afterwards Linux calls the replaced file "(deleted)".
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let clients = clients()?;
    let release = latest(&clients).await?;
    let version = newer(&release.tag_name, &app.package_info().version).ok_or("Desklasso is already up to date.")?;
    let asset = release.assets.iter().find(|asset| asset.name == name).ok_or("This release has no file for this device yet.")?;
    let bytes = download(&clients, asset, Some(state.inner())).await?;

    let folder = app.path().app_cache_dir().map_err(|error| error.to_string())?.join("update");
    let file = folder.join(name);
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(&file, bytes))
        .map_err(|error| format!("Could not save the update: {error}"))?;
    let result = install_package(&window, &file).await;
    let _ = std::fs::remove_dir_all(&folder);
    result?;
    let update = Update { version: version.to_string(), ready: true, installable: false };
    *installed = Some((update.clone(), program));
    Ok(update)
}

/// Starts the installed update and closes this version.
#[tauri::command]
pub async fn restart_to_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let _lifecycle = state.session_lifecycle.lock().await;
    if state.active_tx.lock().await.is_some() {
        return Err("End the current session before updating Desklasso.".into());
    }
    let installed = INSTALLED.lock().await;
    let (_, program) = installed.as_ref().ok_or("No update is ready.")?;
    // main.rs waits for this process to exit; an administrator Desklasso stays one without a new prompt.
    // Android closes Desklasso itself when it installs an update.
    if !cfg!(target_os = "android") {
        std::process::Command::new(program)
            .arg(format!("--wait-for-vmax={}", std::process::id()))
            .spawn()
            .map_err(|error| format!("Could not start the new version: {error}"))?;
    }
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_an_update() {
        let current = Version::new(6, 2, 10);
        assert_eq!(newer("v6.3.0", &current), Some(Version::new(6, 3, 0)));
        for tag in ["v6.2.10", "v6.2.9", "nonsense", ""] {
            assert_eq!(newer(tag, &current), None, "{tag}");
        }
    }

    #[test]
    fn downloads_come_only_from_our_repository() {
        assert!(our_download("https://github.com/VibeXme/Desklasso/releases/download/v8.0.0/Desklasso.exe"));
        for url in ["https://github.com/VibeXme/VmaX/releases/download/v8.0.0/Desklasso.exe", "https://github.com/Other/Desklasso/releases/download/v8.0.0/Desklasso.exe", "http://github.com/VibeXme/Desklasso/releases/download/v8.0.0/Desklasso.exe", "https://github.com/VibeXme/Desklasso2/releases/download/v8.0.0/Desklasso.exe"] {
            assert!(!our_download(url), "{url}");
        }
    }

    #[test]
    fn a_changed_or_unverifiable_file_is_refused() {
        let asset = |digest: Option<&str>| Asset {
            name: "Desklasso.exe".into(),
            size: 3,
            digest: digest.map(str::to_owned),
            browser_download_url: DOWNLOADS.into(),
        };
        let abc = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&asset(Some(abc)), b"abc").is_ok());
        assert!(verify(&asset(Some(abc)), b"abd").is_err());
        assert!(verify(&asset(Some(abc)), b"abcd").is_err());
        assert!(verify(&asset(None), b"abc").is_err());
    }

    #[test]
    fn only_a_copy_the_old_setup_installed_moves() {
        let dir = std::env::temp_dir().join(format!("desklasso-old-install-{}", std::process::id()));
        let (old, chosen) = (dir.join("VmaX"), dir.join("Games"));
        for folder in [&old, &chosen] {
            std::fs::create_dir_all(folder).unwrap();
        }
        assert!(!old_install(&old.join("Desklasso.exe")), "a downloaded program stays where it is");
        std::fs::write(old.join("Uninstall.exe"), b"").unwrap();
        std::fs::write(chosen.join("Uninstall.exe"), b"").unwrap();
        // 8.2 already runs under its new name there, see admin::continue_as_desklasso.
        assert!(old_install(&old.join("Desklasso.exe")));
        assert!(old_install(&old.join("VmaX.exe")));
        assert!(!old_install(&chosen.join("Desklasso.exe")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_swapped_appimage_stays_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("vmax-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("Desklasso-Linux-x86_64.AppImage");
        std::fs::write(&program, "old").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        swap_in(&program, b"new").unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&program).unwrap().permissions().mode() & 0o777, 0o755);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn encrypted_dns_answers_keep_only_usable_addresses() {
        let answers: Vec<DnsAnswer> = [
            r#"{"Status":0,"Answer":[{"name":"objects.githubusercontent.com","type":5,"data":"cdn.example."},
                {"name":"cdn.example","type":1,"data":"185.199.108.133"},{"type":1,"data":"0.0.0.0"},
                {"type":1,"data":"10.0.0.1"},{"type":1,"data":"100.64.0.1"},{"type":1,"data":"127.0.0.1"}]}"#,
            r#"{"Status":0,"Answer":[{"type":28,"data":"2606:50c0:8000::154"},{"type":28,"data":"::1"},{"type":28,"data":"fd00::1"}]}"#,
            r#"{"Status":3}"#,
        ].iter().map(|text| serde_json::from_str(text).unwrap()).collect();
        let found: Vec<String> = addresses(answers.into_iter()).iter().map(|address| address.ip().to_string()).collect();
        assert_eq!(found, ["185.199.108.133", "2606:50c0:8000::154"]);
    }

    #[tokio::test]
    async fn a_download_that_breaks_off_asks_only_for_the_rest() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut ranges = Vec::new();
            for reply in [
                // Promises six bytes and drops the connection after three.
                "HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nabc",
                "HTTP/1.1 206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\n\r\ndef",
            ] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = vec![0; 4096];
                let read = socket.read(&mut request).await.unwrap();
                let request = String::from_utf8_lossy(&request[..read]).to_lowercase();
                ranges.push(request.lines().find(|line| line.starts_with("range:")).map(str::to_owned));
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
            ranges
        });
        let client = reqwest::Client::new();
        let asset = Asset { name: "f".into(), size: 6, digest: None, browser_download_url: format!("http://127.0.0.1:{port}/f") };
        let mut bytes = Vec::new();
        assert!(matches!(download_part(&client, &asset, None, &mut bytes, 6).await, Err(Stop::Failed(_))));
        assert_eq!(bytes, b"abc");
        assert!(download_part(&client, &asset, None, &mut bytes, 6).await.is_ok());
        assert_eq!(bytes, b"abcdef");
        assert_eq!(server.await.unwrap(), [None, Some("range: bytes=3-".into())]);
    }

    #[tokio::test]
    async fn a_failed_request_says_which_server_and_why() {
        // Nothing listens on port 9 here, so the connection is refused.
        let client = reqwest::Client::builder().build().unwrap();
        let error = client.get("http://127.0.0.1:9/file").send().await.unwrap_err();
        let message = describe(&error);
        assert!(message.starts_with("Could not reach 127.0.0.1: "), "{message}");
        assert!(message.to_lowercase().contains("refused"), "{message}");
        assert!(!message.contains("error sending request"), "{message}");
    }

    #[tokio::test]
    async fn the_encrypted_dns_client_still_finds_a_server_when_encrypted_dns_is_unreachable() {
        // 1.1.1.1 and 8.8.8.8 may be blocked; the system's answer is used then.
        let resolver = EncryptedDns { client: reqwest::Client::builder().timeout(Duration::from_millis(300)).build().unwrap() };
        use reqwest::dns::Resolve;
        let found: Vec<SocketAddr> = resolver.resolve("localhost".parse().unwrap()).await.unwrap().collect();
        assert!(found.iter().any(|address| address.ip().is_loopback()), "{found:?}");
    }

    #[test]
    fn a_host_waiting_for_viewers_still_updates() {
        use crate::network::{ConnectionPhase, SessionRole};
        assert!(only_waiting(Some(SessionRole::Host), ConnectionPhase::WaitingForPeer));
        assert!(!only_waiting(Some(SessionRole::Host), ConnectionPhase::Connected));
        // A viewer waits for the host while it joins.
        assert!(!only_waiting(Some(SessionRole::Client), ConnectionPhase::WaitingForPeer));
    }

    #[test]
    fn the_release_page_gives_each_file_and_its_digest() {
        let digest = format!("sha256:{}", "ab".repeat(32));
        let html = format!(
            r#"<a href="/x">Desklasso.exe</a><clipboard-copy aria-label="Copy to clipboard digest for Desklasso.exe" type="button" value="{digest}">
            <clipboard-copy aria-label="Copy to clipboard digest for ../evil" type="button" value="{digest}">
            <clipboard-copy aria-label="Copy to clipboard digest for short.apk" type="button" value="sha256:12">"#
        );
        let assets = page_assets("v9.0.0", &html);
        assert_eq!(assets.len(), 1, "odd names and short digests are skipped");
        assert_eq!(assets[0].name, "Desklasso.exe");
        assert_eq!(assets[0].digest.as_deref(), Some(digest.as_str()));
        assert_eq!(assets[0].browser_download_url, format!("{DOWNLOADS}v9.0.0/Desklasso.exe"));
        assert_eq!(assets[0].size, 0);
    }

    /// The fallback against the live release page, which has no hourly limit.
    #[tokio::test]
    #[ignore = "reads the latest release page on GitHub"]
    async fn the_live_release_page_lists_every_download_with_a_digest() {
        crate::signaling::ensure_rustls_provider();
        let release = from_release_page(&clients().unwrap().system).await.unwrap();
        assert!(newer(&release.tag_name, &Version::new(6, 0, 0)).is_some(), "{}", release.tag_name);
        for name in ["Desklasso.exe", "Desklasso-Android-arm64.apk", "Desklasso-Chromebook.apk", "Desklasso-Linux-x86_64.AppImage", "Desklasso-Linux-amd64.deb", "Desklasso-Linux-x86_64.rpm"] {
            assert!(release.assets.iter().any(|asset| asset.name == name), "{name} missing");
        }
        // The smallest file, end to end: downloaded without a known size, checked by its digest.
        let relay = release.assets.iter().find(|asset| asset.name == "Desklasso-Relay-Linux-x86_64.tar.gz").unwrap();
        download(&clients().unwrap(), relay, None).await.unwrap();
    }

    /// The real thing: downloads the published Desklasso.exe and swaps it in for a running program.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "downloads the latest release from GitHub"]
    async fn replaces_a_running_program_with_the_published_release() {
        crate::signaling::ensure_rustls_provider();
        let dir = std::env::temp_dir().join(format!("vmax-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("Desklasso.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &program).unwrap();
        let mut running = std::process::Command::new(&program).args(["-n", "900", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();

        let client = clients().unwrap();
        let release = latest(&client).await.unwrap();
        let asset = release.assets.iter().find(|asset| asset.name == "Desklasso.exe").unwrap();
        let bytes = download(&client, asset, None).await.unwrap();
        swap_in(&program, &bytes).unwrap();

        assert!(running.try_wait().unwrap().is_none(), "the old program keeps running");
        verify(asset, &std::fs::read(&program).unwrap()).unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
