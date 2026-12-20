//! The host's installed Steam and Epic games. A guest only ever sends the number of a game in
//! this list, so nothing else can be started.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

/// Guests may see and start the games. Off until the host turns it on.
static SHARED: AtomicBool = AtomicBool::new(false);
pub const PAGE: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub id: u32,
    pub name: String,
}

pub fn shared() -> bool {
    SHARED.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn share_games(on: bool) {
    SHARED.store(on, Ordering::Relaxed);
}

/// This computer's own games.
#[tauri::command]
pub async fn list_games() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(list).await.map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn start_game(id: u32) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || start(id)).await.map_err(|error| error.to_string())?
}

pub fn list() -> Vec<Game> {
    installed().into_iter().map(|(name, link)| Game { id: number(&link), name }).collect()
}

pub fn start(id: u32) -> Result<String, String> {
    let (name, link) = installed().into_iter().find(|(_, link)| number(link) == id).ok_or("That game is not installed any more.")?;
    open(&link)?;
    Ok(name)
}

fn number(link: &str) -> u32 {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(link.as_bytes());
    u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]])
}

/// Names and the links that start them, by name.
fn installed() -> Vec<(String, String)> {
    #[cfg(desktop)]
    {
        let mut games = steam();
        #[cfg(target_os = "windows")]
        games.extend(epic());
        games.sort_by_key(|(name, _)| name.to_lowercase());
        games.dedup();
        games
    }
    #[cfg(not(desktop))]
    vec![]
}

#[cfg(desktop)]
fn open(link: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        // Through Explorer, so a launcher does not start as administrator because Desklasso is one.
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        std::process::Command::new(std::path::Path::new(&windows).join("explorer.exe"))
            .arg(link)
            .spawn()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    tauri_plugin_opener::open_url(link, None::<&str>).map_err(|error| error.to_string())
}

#[cfg(not(desktop))]
fn open(_: &str) -> Result<(), String> {
    Err("Games are started on computers only".into())
}

/// The first value of `key` in Valve's `"key"  "value"` format.
#[cfg(desktop)]
fn values<'a>(text: &'a str, key: &'a str) -> impl Iterator<Item = String> + 'a {
    text.lines().filter_map(move |line| {
        let rest = line.trim().strip_prefix('"')?.strip_prefix(key)?.strip_prefix('"')?.trim();
        Some(rest.strip_prefix('"')?.strip_suffix('"')?.replace("\\\\", "\\").replace("\\\"", "\""))
    })
}

#[cfg(desktop)]
fn steam_game(manifest: &str) -> Option<(String, String)> {
    let id = values(manifest, "appid").next().filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))?;
    let name = values(manifest, "name").next().and_then(|name| clean(&name))?;
    let tool = id == "228980" || name.starts_with("Proton ") || name.starts_with("Steam Linux Runtime") || name.starts_with("Steamworks ");
    (!tool).then(|| (name, format!("steam://rungameid/{id}")))
}

#[cfg(desktop)]
fn clean(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|ch| !ch.is_control()).take(60).collect();
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

#[cfg(desktop)]
fn steam() -> Vec<(String, String)> {
    let mut games = vec![];
    for root in steam_folders() {
        let libraries = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let mut folders: Vec<std::path::PathBuf> = values(&libraries, "path").map(Into::into).collect();
        if folders.is_empty() {
            folders.push(root);
        }
        for folder in folders {
            for file in std::fs::read_dir(folder.join("steamapps")).into_iter().flatten().flatten() {
                if file.path().extension().is_some_and(|extension| extension == "acf") {
                    games.extend(std::fs::read_to_string(file.path()).ok().and_then(|text| steam_game(&text)));
                }
            }
        }
    }
    games
}

#[cfg(target_os = "windows")]
fn steam_folders() -> Vec<std::path::PathBuf> {
    use windows::{Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY, RegGetValueW}, core::w};
    let mut path = [0u16; 512];
    let mut bytes = std::mem::size_of_val(&path) as u32;
    // The machine's entry: Desklasso may run as another user than the one who plays.
    let found = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Valve\\Steam"),
            w!("InstallPath"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6432KEY,
            None,
            Some(path.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if found.is_err() {
        return vec![];
    }
    let len = path.iter().position(|unit| *unit == 0).unwrap_or(path.len());
    vec![String::from_utf16_lossy(&path[..len]).into()]
}

#[cfg(all(desktop, not(target_os = "windows")))]
fn steam_folders() -> Vec<std::path::PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else { return vec![] };
    [".local/share/Steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam"]
        .iter()
        .map(|folder| home.join(folder))
        .filter(|folder| folder.join("steamapps").is_dir())
        .collect()
}

#[cfg(target_os = "windows")]
fn epic_game(manifest: &str) -> Option<(String, String)> {
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let part = |key: &str| {
        let value = manifest.get(key)?.as_str()?;
        (!value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))).then_some(value)
    };
    // Add-ons name the game they belong to.
    if manifest.get("MainGameAppName").and_then(|name| name.as_str()).is_some_and(|main| !main.is_empty() && Some(main) != part("AppName")) {
        return None;
    }
    let link = format!(
        "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true",
        part("CatalogNamespace")?, part("CatalogItemId")?, part("AppName")?
    );
    Some((clean(manifest.get("DisplayName")?.as_str()?)?, link))
}

#[cfg(target_os = "windows")]
fn epic() -> Vec<(String, String)> {
    let Some(data) = std::env::var_os("ProgramData") else { return vec![] };
    let folder = std::path::Path::new(&data).join("Epic\\EpicGamesLauncher\\Data\\Manifests");
    std::fs::read_dir(folder).into_iter().flatten().flatten()
        .filter(|file| file.path().extension().is_some_and(|extension| extension == "item"))
        .filter_map(|file| epic_game(&std::fs::read_to_string(file.path()).ok()?))
        .collect()
}

#[cfg(all(test, target_os = "windows"))]
#[test]
fn games_are_read_from_steam_and_epic_files() {
    let steam = "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal 2\"\n}";
    assert_eq!(steam_game(steam), Some(("Portal 2".into(), "steam://rungameid/620".into())));
    assert_eq!(steam_game(&steam.replace("620", "228980")), None);
    assert_eq!(steam_game(&steam.replace("620", "6&calc")), None);
    assert_eq!(values("\t\"path\"\t\t\"D:\\\\Steam Library\"", "path").next().as_deref(), Some("D:\\Steam Library"));
    let epic = r#"{"DisplayName":"Rocket","CatalogNamespace":"ns1","CatalogItemId":"it2","AppName":"Sugar","MainGameAppName":"Sugar"}"#;
    assert_eq!(epic_game(epic), Some(("Rocket".into(), "com.epicgames.launcher://apps/ns1%3Ait2%3ASugar?action=launch&silent=true".into())));
    assert_eq!(epic_game(&epic.replace("ns1", "a b")), None);
    assert_eq!(epic_game(&epic.replace(r#""MainGameAppName":"Sugar""#, r#""MainGameAppName":"Other""#)), None);
}
