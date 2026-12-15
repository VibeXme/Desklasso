//! Keeps VmaX up to date from its own GitHub releases.
//!
//! Every download is checked against the SHA-256 GitHub publishes for the file. Windows and
//! the AppImage are one file, so they swap it themselves for the next start. Android and the
//! deb and rpm packages belong to the system, which installs the update once the person agrees.
// shortcut: trusts HTTPS and the GitHub account, like a manual download; add a release
// signature (or Authenticode) to survive a stolen GitHub account.

use semver::Version;
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, time::Duration};
use tauri::{AppHandle, State};
use tokio::sync::Mutex;

use crate::commands::AppState;

const LATEST: &str = "https://api.github.com/repos/VibeXme/VmaX/releases/latest";
const DOWNLOADS: &str = "https://github.com/VibeXme/VmaX/releases/download/";
const RELEASES: &str = "https://github.com/VibeXme/VmaX/releases/";
const MAX_BYTES: usize = 500 * 1024 * 1024;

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
    let (new, old) = (program.with_extension("vmax-new"), program.with_extension("vmax-old"));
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

/// The release file this copy of VmaX came from, and the program to swap when that is enough.
fn package(app: &AppHandle) -> Option<(&'static str, Option<PathBuf>)> {
    let _ = app;
    if cfg!(debug_assertions) {
        return None;
    }
    #[cfg(windows)]
    return Some(("VmaX.exe", Some(std::env::current_exe().ok()?)));
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    return Some(("VmaX-Android-arm64.apk", None));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use tauri::{Manager, utils::{config::BundleType, platform::bundle_type}};
        match bundle_type()? {
            BundleType::AppImage => Some(("VmaX-Linux-x86_64.AppImage", Some(app.env().appimage?.into()))),
            // The Arch package (PKGBUILD) reuses the .deb but has no apt to install an update with.
            BundleType::Deb if !Path::new("/usr/bin/apt-get").exists() => None,
            BundleType::Deb => Some(("VmaX-Linux-amd64.deb", None)),
            BundleType::Rpm => Some(("VmaX-Linux-x86_64.rpm", None)),
            _ => None,
        }
    }
    #[cfg(not(any(
        windows,
        all(target_os = "android", target_arch = "aarch64"),
        all(target_os = "linux", target_arch = "x86_64")
    )))]
    None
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

/// Hands the APK to Android's installer and waits for its answer. Android closes VmaX on success.
#[cfg(target_os = "android")]
async fn install_package(window: &tauri::WebviewWindow, file: &Path) -> Result<(), String> {
    use jni::objects::{JString, JValue};
    let (reply, handles) = tokio::sync::oneshot::channel();
    window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _webview| {
            let found = (|| {
                let name = env.new_string("com.vmax.app.VmaxUpdater")?;
                let class = env
                    .call_method(activity, "getAppClass", "(Ljava/lang/String;)Ljava/lang/Class;", &[JValue::Object(&name)])?
                    .l()?;
                Ok::<_, jni::errors::Error>((env.get_java_vm()?, env.new_global_ref(activity)?, env.new_global_ref(class)?))
            })();
            if found.is_err() {
                let _ = env.exception_clear();
            }
            let _ = reply.send(found.map_err(|error| error.to_string()));
        });
    }).map_err(|error| error.to_string())?;
    let (vm, activity, class) = handles.await.map_err(|error| error.to_string())??;
    let file = file.to_string_lossy().into_owned();
    // Waits for the person, so it must stay off Android's main thread and the async workers.
    let answer = tokio::task::spawn_blocking(move || {
        let mut env = vm.attach_current_thread()?;
        let result = (|| {
            let file = env.new_string(file)?;
            let answer = env
                .call_static_method(
                    &class,
                    "install",
                    "(Landroid/app/Activity;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(activity.as_obj()), JValue::Object(&file)],
                )?
                .l()?;
            Ok::<String, jni::errors::Error>(env.get_string(&JString::from(answer))?.into())
        })();
        if result.is_err() {
            let _ = env.exception_clear();
        }
        result
    }).await.map_err(|error| error.to_string())?.map_err(|error| error.to_string())?;
    if answer.is_empty() { Ok(()) } else { Err(answer) }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
async fn install_package(_: &tauri::WebviewWindow, _: &Path) -> Result<(), String> {
    Err("VmaX updates itself here.".into())
}

/// GitHub's API answers 60 requests an hour per address, which people sharing a mobile
/// network's address run out of. The release page has no such limit and shows the same digests.
async fn latest(client: &reqwest::Client) -> Result<Release, String> {
    let api = async {
        client.get(LATEST).timeout(Duration::from_secs(20)).send().await
            .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())?
            .json().await.map_err(|error| error.to_string())
    };
    match api.await {
        Ok(release) => Ok(release),
        Err(error) => from_release_page(client).await.map_err(|_| error),
    }
}

async fn from_release_page(client: &reqwest::Client) -> Result<Release, String> {
    let get = |url: String| async move {
        client.get(url).timeout(Duration::from_secs(20)).send().await
            .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())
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

/// Stops as soon as a viewer joins: streaming needs the bandwidth.
async fn download(client: &reqwest::Client, asset: &Asset, state: Option<&AppState>) -> Result<Vec<u8>, String> {
    if !asset.browser_download_url.starts_with(DOWNLOADS) || asset.size > MAX_BYTES {
        return Err("The update has an unexpected address or size.".into());
    }
    let mut response = client.get(&asset.browser_download_url).send().await
        .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())?;
    let limit = if asset.size == 0 { MAX_BYTES } else { asset.size };
    let mut bytes = Vec::with_capacity(asset.size);
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if let Some(state) = state && streaming(state).await {
            return Err("A session started, so the update waits.".into());
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() > limit {
            break;
        }
    }
    verify(asset, &bytes)?;
    Ok(bytes)
}

fn client() -> Result<reqwest::Client, String> {
    crate::turn_relay::https()
        .user_agent("VmaX")
        .https_only(true)
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())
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
        let _ = std::fs::remove_file(program.with_extension("vmax-old"));
    }
    let client = client()?;
    let release = latest(&client).await?;
    let Some(version) = newer(&release.tag_name, &app.package_info().version) else {
        return Ok(None);
    };
    let mut update = Update { version: version.to_string(), ready: false, installable: false };
    if let Some((name, program)) = package
        && let Some(asset) = release.assets.iter().find(|asset| asset.name == name)
    {
        let Some(program) = program else {
            update.installable = true;
            return Ok(Some(update));
        };
        let bytes = download(&client, asset, Some(state.inner())).await?;
        match swap_in(&program, &bytes) {
            Ok(()) => {
                update.ready = true;
                *installed = Some((update.clone(), program));
            }
            // A read-only folder: the UI offers the download page instead.
            Err(error) => tracing::warn!(%error, "could not replace VmaX with the update"),
        }
    }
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
        return Err("Download this update from the VmaX website.".into());
    };
    // Read before installing: afterwards Linux calls the replaced file "(deleted)".
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let client = client()?;
    let release = latest(&client).await?;
    let version = newer(&release.tag_name, &app.package_info().version).ok_or("VmaX is already up to date.")?;
    let asset = release.assets.iter().find(|asset| asset.name == name).ok_or("This release has no file for this device yet.")?;
    let bytes = download(&client, asset, Some(state.inner())).await?;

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
        return Err("End the current session before updating VmaX.".into());
    }
    let installed = INSTALLED.lock().await;
    let (_, program) = installed.as_ref().ok_or("No update is ready.")?;
    // main.rs waits for this process to exit; an administrator VmaX stays one without a new prompt.
    // Android closes VmaX itself when it installs an update.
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
    fn a_changed_or_unverifiable_file_is_refused() {
        let asset = |digest: Option<&str>| Asset {
            name: "VmaX.exe".into(),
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

    #[cfg(unix)]
    #[test]
    fn a_swapped_appimage_stays_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("vmax-swap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("VmaX-Linux-x86_64.AppImage");
        std::fs::write(&program, "old").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        swap_in(&program, b"new").unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&program).unwrap().permissions().mode() & 0o777, 0o755);
        std::fs::remove_dir_all(&dir).unwrap();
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
            r#"<a href="/x">VmaX.exe</a><clipboard-copy aria-label="Copy to clipboard digest for VmaX.exe" type="button" value="{digest}">
            <clipboard-copy aria-label="Copy to clipboard digest for ../evil" type="button" value="{digest}">
            <clipboard-copy aria-label="Copy to clipboard digest for short.apk" type="button" value="sha256:12">"#
        );
        let assets = page_assets("v9.0.0", &html);
        assert_eq!(assets.len(), 1, "odd names and short digests are skipped");
        assert_eq!(assets[0].name, "VmaX.exe");
        assert_eq!(assets[0].digest.as_deref(), Some(digest.as_str()));
        assert_eq!(assets[0].browser_download_url, format!("{DOWNLOADS}v9.0.0/VmaX.exe"));
        assert_eq!(assets[0].size, 0);
    }

    /// The fallback against the live release page, which has no hourly limit.
    #[tokio::test]
    #[ignore = "reads the latest release page on GitHub"]
    async fn the_live_release_page_lists_every_download_with_a_digest() {
        crate::signaling::ensure_rustls_provider();
        let release = from_release_page(&client().unwrap()).await.unwrap();
        assert!(newer(&release.tag_name, &Version::new(6, 0, 0)).is_some(), "{}", release.tag_name);
        for name in ["VmaX.exe", "VmaX-Android-arm64.apk", "VmaX-Linux-x86_64.AppImage", "VmaX-Linux-amd64.deb", "VmaX-Linux-x86_64.rpm"] {
            assert!(release.assets.iter().any(|asset| asset.name == name), "{name} missing");
        }
        // The smallest file, end to end: downloaded without a known size, checked by its digest.
        let relay = release.assets.iter().find(|asset| asset.name == "VmaX-Relay-Linux-x86_64.tar.gz").unwrap();
        download(&client().unwrap(), relay, None).await.unwrap();
    }

    /// The real thing: downloads the published VmaX.exe and swaps it in for a running program.
    #[cfg(windows)]
    #[tokio::test]
    #[ignore = "downloads the latest release from GitHub"]
    async fn replaces_a_running_program_with_the_published_release() {
        crate::signaling::ensure_rustls_provider();
        let dir = std::env::temp_dir().join(format!("vmax-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("VmaX.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &program).unwrap();
        let mut running = std::process::Command::new(&program).args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null()).spawn().unwrap();

        let client = client().unwrap();
        let release = latest(&client).await.unwrap();
        let asset = release.assets.iter().find(|asset| asset.name == "VmaX.exe").unwrap();
        let bytes = download(&client, asset, None).await.unwrap();
        swap_in(&program, &bytes).unwrap();

        assert!(running.try_wait().unwrap().is_none(), "the old program keeps running");
        verify(asset, &std::fs::read(&program).unwrap()).unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
