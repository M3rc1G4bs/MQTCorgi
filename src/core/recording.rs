use crate::core::{QoSLevel, RecordingSummary};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const SCHEMA_VERSION: u32 = 1;

/// Encoding used to store a recorded message payload on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PayloadEncoding {
    Utf8,
    Base64,
}

/// Errors that can occur when encoding, decoding, saving, or loading recordings.
#[derive(Debug, Error)]
pub enum RecordingError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("Unsupported recording schema version: {0}")]
    UnsupportedSchema(u32),
}

/// A single MQTT message captured during a recording session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedMessage {
    pub offset_us: u64,
    pub topic: String,
    pub qos: QoSLevel,
    pub retain: bool,
    pub payload_encoding: PayloadEncoding,
    pub payload: String,
}

impl RecordedMessage {
    /// Creates a `RecordedMessage` from raw payload bytes.
    ///
    /// Valid UTF-8 payloads are stored verbatim; invalid UTF-8 payloads are Base64-encoded.
    pub fn from_bytes(
        offset_us: u64,
        topic: impl Into<String>,
        qos: QoSLevel,
        retain: bool,
        bytes: &[u8],
    ) -> Self {
        let (payload_encoding, payload) = match std::str::from_utf8(bytes) {
            Ok(text) => (PayloadEncoding::Utf8, text.to_owned()),
            Err(_) => (PayloadEncoding::Base64, BASE64_STANDARD.encode(bytes)),
        };

        Self {
            offset_us,
            topic: topic.into(),
            qos,
            retain,
            payload_encoding,
            payload,
        }
    }

    /// Decodes the stored payload back into raw bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, RecordingError> {
        match self.payload_encoding {
            PayloadEncoding::Utf8 => Ok(self.payload.as_bytes().to_vec()),
            PayloadEncoding::Base64 => Ok(BASE64_STANDARD.decode(&self.payload)?),
        }
    }
}

/// On-disk representation of a recorded MQTT topic stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordingFile {
    pub schema_version: u32,
    pub recorded_at_utc: String,
    pub source_topic: String,
    pub message_count: usize,
    pub total_duration_us: u64,
    pub messages: Vec<RecordedMessage>,
}

impl RecordingFile {
    /// Builds a lightweight [`RecordingSummary`] from this recording.
    pub fn summary(&self, file_path: Option<PathBuf>) -> RecordingSummary {
        RecordingSummary {
            source_topic: self.source_topic.clone(),
            message_count: self.message_count,
            total_duration_us: self.total_duration_us,
            file_path,
        }
    }
}

/// Atomically saves a [`RecordingFile`] to disk as pretty-printed JSON via `.tmp` + rename.
pub fn save_to_path(file: &RecordingFile, path: &Path) -> Result<(), RecordingError> {
    let bytes = serde_json::to_vec_pretty(file)?;
    atomic_write(path, &bytes)?;
    Ok(())
}

/// Loads a [`RecordingFile`] from disk and verifies its `schema_version`.
pub fn load_from_path(path: &Path) -> Result<RecordingFile, RecordingError> {
    let bytes = std::fs::read(path)?;
    let recording: RecordingFile = serde_json::from_slice(&bytes)?;
    if recording.schema_version != SCHEMA_VERSION {
        return Err(RecordingError::UnsupportedSchema(recording.schema_version));
    }
    Ok(recording)
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let tmp_path = temp_path_for(path);
    {
        let mut out = File::create(&tmp_path)?;
        out.write_all(bytes)?;
        out.flush()?;
    }
    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    let mut tmp_name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| OsString::from("recording"));
    tmp_name.push(".tmp");
    path.with_file_name(tmp_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "mqttcorgi-recording-{label}-{}.json",
            uuid::Uuid::new_v4()
        ))
    }

    #[test]
    fn utf8_json_payload_preserves_key_order_and_whitespace_byte_for_byte() {
        let raw_payload = b"{\n  \"z_key\":  42,\t\"a_key\": \"hello\",  \"nested\": {\"b\":1,\"a\":2}\n}";
        let msg = RecordedMessage::from_bytes(
            125_000,
            "sensors/room1/data",
            QoSLevel::AtLeastOnce,
            true,
            raw_payload,
        );
        assert_eq!(msg.payload_encoding, PayloadEncoding::Utf8);

        let recording = RecordingFile {
            schema_version: SCHEMA_VERSION,
            recorded_at_utc: "2026-12-08T13:40:00Z".to_string(),
            source_topic: "sensors/+/data".to_string(),
            message_count: 1,
            total_duration_us: 125_000,
            messages: vec![msg],
        };

        let path = temp_path("utf8");
        save_to_path(&recording, &path).expect("save_to_path failed");
        let loaded = load_from_path(&path).expect("load_from_path failed");
        let _ = std::fs::remove_file(&path);

        assert_eq!(loaded, recording);
        let decoded = loaded.messages[0].to_bytes().expect("to_bytes failed");
        assert_eq!(decoded.as_slice(), raw_payload);
    }

    #[test]
    fn non_utf8_binary_payload_round_trips_via_base64_losslessly() {
        let binary_payload: Vec<u8> = vec![0x00, 0xFF, 0xFE, 0x80, 0x13, 0x37, 0xC0, 0xAF, 0x01];
        let msg = RecordedMessage::from_bytes(
            0,
            "devices/bin",
            QoSLevel::ExactlyOnce,
            false,
            &binary_payload,
        );
        assert_eq!(msg.payload_encoding, PayloadEncoding::Base64);

        let recording = RecordingFile {
            schema_version: SCHEMA_VERSION,
            recorded_at_utc: "2026-12-08T13:40:00Z".to_string(),
            source_topic: "devices/bin".to_string(),
            message_count: 1,
            total_duration_us: 0,
            messages: vec![msg],
        };

        let path = temp_path("binary");
        save_to_path(&recording, &path).expect("save_to_path failed");
        let loaded = load_from_path(&path).expect("load_from_path failed");
        let _ = std::fs::remove_file(&path);

        let decoded = loaded.messages[0].to_bytes().expect("to_bytes failed");
        assert_eq!(decoded, binary_payload);
    }

    #[test]
    fn unsupported_schema_version_returns_error() {
        let recording = RecordingFile {
            schema_version: SCHEMA_VERSION + 99,
            recorded_at_utc: "2026-12-08T13:40:00Z".to_string(),
            source_topic: "t".to_string(),
            message_count: 0,
            total_duration_us: 0,
            messages: Vec::new(),
        };

        let path = temp_path("bad-schema");
        save_to_path(&recording, &path).expect("save_to_path failed");
        let err = load_from_path(&path).expect_err("expected UnsupportedSchema error");
        let _ = std::fs::remove_file(&path);

        assert!(matches!(err, RecordingError::UnsupportedSchema(v) if v == SCHEMA_VERSION + 99));
    }
}
