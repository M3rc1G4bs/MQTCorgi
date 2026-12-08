use crate::core::ConnectionProfile;
use keyring::Entry;
use std::ffi::OsString;
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

const KEYRING_SERVICE: &str = "MQTCorgi";

/// Errors that can occur when loading, saving, or managing connection profiles and credentials.
#[derive(Debug, Error)]
pub enum ProfileStoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Credential store error: {0}")]
    Keyring(#[from] keyring::Error),
    #[error("Could not resolve application configuration directory")]
    ConfigDirUnavailable,
}

/// Returns the default path to the `profiles.json` file in the user's configuration directory.
pub fn profiles_file_path() -> Result<PathBuf, ProfileStoreError> {
    let proj_dirs = directories::ProjectDirs::from("", "", KEYRING_SERVICE)
        .ok_or(ProfileStoreError::ConfigDirUnavailable)?;
    Ok(proj_dirs.config_dir().join("profiles.json"))
}

/// Loads saved connection profiles from the default configuration file.
///
/// Returns a single default profile if the file does not exist yet.
pub fn load_profiles() -> Result<Vec<ConnectionProfile>, ProfileStoreError> {
    let path = profiles_file_path()?;
    load_profiles_from_path(&path)
}

/// Loads saved connection profiles from the given file path.
///
/// Returns a single default profile if the file does not exist yet.
pub fn load_profiles_from_path(path: &Path) -> Result<Vec<ConnectionProfile>, ProfileStoreError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(vec![ConnectionProfile::default()]),
        Err(err) => Err(err.into()),
    }
}

/// Atomically saves connection profiles to the default configuration file.
pub fn save_profiles(profiles: &[ConnectionProfile]) -> Result<(), ProfileStoreError> {
    let path = profiles_file_path()?;
    save_profiles_to_path(profiles, &path)
}

/// Atomically saves connection profiles to the specified path via a `.tmp` file and rename.
pub fn save_profiles_to_path(
    profiles: &[ConnectionProfile],
    path: &Path,
) -> Result<(), ProfileStoreError> {
    let bytes = serde_json::to_vec_pretty(profiles)?;
    atomic_write(path, &bytes)?;
    Ok(())
}

/// Saves a profile's password in the OS credential manager.
pub fn save_password(profile_id: &str, password: &str) -> Result<(), ProfileStoreError> {
    let entry = Entry::new(KEYRING_SERVICE, profile_id)?;
    entry.set_password(password)?;
    Ok(())
}

/// Loads a profile's password from the OS credential manager, returning `None` if absent.
pub fn load_password(profile_id: &str) -> Result<Option<String>, ProfileStoreError> {
    let entry = Entry::new(KEYRING_SERVICE, profile_id)?;
    match entry.get_password() {
        Ok(pw) => Ok(Some(pw)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Deletes a profile's stored password from the OS credential manager, ignoring missing entries.
pub fn delete_password(profile_id: &str) -> Result<(), ProfileStoreError> {
    let entry = Entry::new(KEYRING_SERVICE, profile_id)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let tmp_path = temp_path_for(path);
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.flush()?;
    }
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut tmp_name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| OsString::from("profiles"));
    tmp_name.push(".tmp");
    path.with_file_name(tmp_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("mqttcorgi-profiles-{label}-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn missing_file_returns_default_profile() {
        let dir = temp_dir("missing");
        let path = dir.join("profiles.json");
        let loaded = load_profiles_from_path(&path).expect("should succeed on missing file");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].host, "127.0.0.1");
        assert_eq!(loaded[0].port, 1883);
    }

    #[test]
    fn json_round_trip_and_atomic_overwrite() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join("profiles.json");

        let p1 = ConnectionProfile {
            id: "prof-1".to_string(),
            name: "Broker A".to_string(),
            host: "broker.example.com".to_string(),
            port: 1884,
            client_id: "corgi-1".to_string(),
            clean_session: false,
            keep_alive_secs: 60,
            username: Some("alice".to_string()),
            save_password: true,
        };
        let p2 = ConnectionProfile {
            id: "prof-2".to_string(),
            name: "Broker B".to_string(),
            ..ConnectionProfile::default()
        };

        save_profiles_to_path(&[p1.clone(), p2.clone()], &path).expect("initial save failed");
        let loaded = load_profiles_from_path(&path).expect("initial load failed");
        assert_eq!(loaded, vec![p1.clone(), p2]);

        // Overwrite atomically and ensure .tmp does not linger.
        save_profiles_to_path(std::slice::from_ref(&p1), &path).expect("overwrite save failed");
        let reloaded = load_profiles_from_path(&path).expect("reloaded failed");
        assert_eq!(reloaded, vec![p1]);
        assert!(!temp_path_for(&path).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
