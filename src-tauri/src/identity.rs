//! Persistent device identity.
//!
//! Every Desklasso install owns one Ed25519 key pair and one UUIDv4 `device_id`,
//! stored in the app local data directory. The secret never leaves the machine.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const IDENTITY_FILE: &str = "device-identity-ed25519.json";

/// On-disk identity. On Windows the Ed25519 seed is sealed to the current user
/// with DPAPI; older plaintext identities are migrated without changing keys.
/// Other platforms store the seed in their app-local private directory.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIdentity {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub public_key: String,
    secret_key: String,
    pub created_at_ms: u64,
}

/// The public half, for the UI.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentitySummary {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub public_key: String,
    /// First 8 bytes of SHA-256(public_key), hex. Stable, short, non-secret.
    pub fingerprint: String,
    pub can_host: bool,
}

impl DeviceIdentity {
    pub fn load_or_create(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(raw) => {
                let mut identity: Self =
                    serde_json::from_str(&raw).map_err(|_| "Invalid device identity file")?;
                if hex::encode(identity.signing_key()?.verifying_key().to_bytes())
                    != identity.public_key
                {
                    return Err("Device identity key does not match".into());
                }
                // Preserve legacy identity and therefore trusted friend/device records.
                // On Windows, migrate the unprotected seed to a DPAPI blob atomically.
                #[cfg(windows)]
                if !identity.secret_key.starts_with("dpapi:") {
                    let seed = identity.signing_key()?.to_bytes();
                    identity.secret_key = protect_seed(&seed)?;
                    crate::connections::write_json(path, &identity)
                        .map_err(|err| err.to_string())?;
                }
                return Ok(identity);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.to_string()),
        }

        let mut seed = [0u8; 32];
        rand::RngCore::fill_bytes(&mut rand::rng(), &mut seed);
        let signing = SigningKey::from_bytes(&seed);
        #[cfg(windows)]
        let secret_key = protect_seed(&seed)?;
        #[cfg(not(windows))]
        let secret_key = b64().encode(seed);
        let identity = Self {
            device_id: new_uuid_v4(),
            device_name: default_device_name(),
            platform: std::env::consts::OS.to_string(),
            public_key: hex::encode(signing.verifying_key().to_bytes()),
            secret_key,
            created_at_ms: now_ms(),
        };
        match crate::connections::create_json(path, &identity) {
            Ok(()) => Ok(identity),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Self::load_or_create(path)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    pub fn signing_key(&self) -> Result<SigningKey, String> {
        #[cfg(windows)]
        let seed = if let Some(blob) = self.secret_key.strip_prefix("dpapi:") {
            let encrypted = b64()
                .decode(blob.as_bytes())
                .map_err(|_| "Invalid protected device identity")?;
            crate::presence::protect(&encrypted, false)?
        } else {
            b64()
                .decode(self.secret_key.as_bytes())
                .map_err(|_| "Invalid legacy device identity")?
        };
        #[cfg(not(windows))]
        let seed = b64()
            .decode(self.secret_key.as_bytes())
            .map_err(|_| "Invalid device identity")?;
        let seed: [u8; 32] = seed
            .try_into()
            .map_err(|_| "device identity secret must be 32 bytes".to_string())?;
        Ok(SigningKey::from_bytes(&seed))
    }

    pub fn fingerprint(&self) -> String {
        fingerprint_of(&self.public_key)
    }

    pub fn summary(&self, can_host: bool) -> IdentitySummary {
        IdentitySummary {
            device_id: self.device_id.clone(),
            device_name: self.device_name.clone(),
            platform: self.platform.clone(),
            public_key: self.public_key.clone(),
            fingerprint: self.fingerprint(),
            can_host,
        }
    }
}

pub fn fingerprint_of(public_key_hex: &str) -> String {
    let digest = Sha256::digest(public_key_hex.trim().to_ascii_lowercase().as_bytes());
    hex::encode(&digest[..8])
}

pub fn identity_path(dir: &Path) -> PathBuf {
    dir.join(IDENTITY_FILE)
}

#[cfg(windows)]
fn protect_seed(seed: &[u8; 32]) -> Result<String, String> {
    let encrypted = crate::presence::protect(seed, true)?;
    Ok(format!("dpapi:{}", b64().encode(encrypted)))
}

fn b64() -> base64::engine::general_purpose::GeneralPurpose {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "Desklasso device".to_string())
}

/// RFC 4122 version 4 UUID, generated from the OS CSPRNG.
pub fn new_uuid_v4() -> String {
    let mut bytes = [0u8; 16];
    rand::RngCore::fill_bytes(&mut rand::rng(), &mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let h = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

#[cfg(test)]
#[test]
fn device_identity_persists() {
    let dir = std::env::temp_dir().join(format!("vmax-identity-test-{}", new_uuid_v4()));
    let path = identity_path(&dir);
    let identity = DeviceIdentity::load_or_create(&path).unwrap();
    let loaded = DeviceIdentity::load_or_create(&path).unwrap();
    assert_eq!(loaded.device_id, identity.device_id);
    assert_eq!(loaded.public_key, identity.public_key);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(dir.join("device-identity-ed25519.json.lock")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn device_identity_seed_is_protected_and_legacy_identity_is_migrated() {
    let dir = std::env::temp_dir().join(format!("vmax-protected-identity-{}", new_uuid_v4()));
    let path = identity_path(&dir);
    let identity = DeviceIdentity::load_or_create(&path).unwrap();
    let disk = std::fs::read_to_string(&path).unwrap();
    assert!(disk.contains("dpapi:"));
    assert!(!disk.contains(&b64().encode(identity.signing_key().unwrap().to_bytes())));

    // Previously installed identities remain the same device after migration.
    let mut legacy = identity.clone();
    legacy.secret_key = b64().encode(identity.signing_key().unwrap().to_bytes());
    crate::connections::write_json(&path, &legacy).unwrap();
    let migrated = DeviceIdentity::load_or_create(&path).unwrap();
    assert_eq!(migrated.device_id, identity.device_id);
    assert_eq!(migrated.public_key, identity.public_key);
    assert!(std::fs::read_to_string(&path).unwrap().contains("dpapi:"));
    assert_eq!(migrated.signing_key().unwrap(), identity.signing_key().unwrap());

    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(dir.join("device-identity-ed25519.json.lock")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
