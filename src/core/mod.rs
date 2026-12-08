pub mod mqtt_actor;
pub mod profiles;
pub mod recorder;
pub mod recording;
pub mod replayer;
pub mod timer;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// MQTT Quality of Service level supported in v1 (MQTT 3.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum QoSLevel {
    #[default]
    AtMostOnce = 0,
    AtLeastOnce = 1,
    ExactlyOnce = 2,
}

impl QoSLevel {
    pub fn as_u8(self) -> u8 {
        match self {
            QoSLevel::AtMostOnce => 0,
            QoSLevel::AtLeastOnce => 1,
            QoSLevel::ExactlyOnce => 2,
        }
    }

    pub fn from_u8(val: u8) -> Self {
        match val {
            1 => QoSLevel::AtLeastOnce,
            2 => QoSLevel::ExactlyOnce,
            _ => QoSLevel::AtMostOnce,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            QoSLevel::AtMostOnce => "QoS 0",
            QoSLevel::AtLeastOnce => "QoS 1",
            QoSLevel::ExactlyOnce => "QoS 2",
        }
    }
}

impl From<QoSLevel> for rumqttc::QoS {
    fn from(val: QoSLevel) -> Self {
        match val {
            QoSLevel::AtMostOnce => rumqttc::QoS::AtMostOnce,
            QoSLevel::AtLeastOnce => rumqttc::QoS::AtLeastOnce,
            QoSLevel::ExactlyOnce => rumqttc::QoS::ExactlyOnce,
        }
    }
}

impl From<rumqttc::QoS> for QoSLevel {
    fn from(val: rumqttc::QoS) -> Self {
        match val {
            rumqttc::QoS::AtMostOnce => QoSLevel::AtMostOnce,
            rumqttc::QoS::AtLeastOnce => QoSLevel::AtLeastOnce,
            rumqttc::QoS::ExactlyOnce => QoSLevel::ExactlyOnce,
        }
    }
}

/// Origin/direction of a message displayed in the message feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageDirection {
    Incoming,
    ManualOut,
    ReplayOut,
}

/// A message held in memory for UI inspection.
#[derive(Debug, Clone)]
pub struct MqttMessage {
    pub id: u64,
    pub received_at: DateTime<Local>,
    pub topic: String,
    pub payload: Vec<u8>,
    pub qos: QoSLevel,
    pub retain: bool,
    pub direction: MessageDirection,
}

/// Saved broker connection profile (plain TCP mqtt:// in v1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectionProfile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub client_id: String,
    pub clean_session: bool,
    pub keep_alive_secs: u16,
    pub username: Option<String>,
    pub save_password: bool,
}

impl Default for ConnectionProfile {
    fn default() -> Self {
        let short_id = uuid::Uuid::new_v4().to_string();
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "Local MQTT".to_string(),
            host: "127.0.0.1".to_string(),
            port: 1883,
            client_id: format!("mqttcorgi-{}", &short_id[..8]),
            clean_session: true,
            keep_alive_secs: 30,
            username: None,
            save_password: false,
        }
    }
}

/// Active connection lifecycle state.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Reconnecting {
        attempt: u32,
        last_error: String,
    },
    Error(String),
}

/// Lightweight summary of a loaded recording file.
#[derive(Debug, Clone)]
pub struct RecordingSummary {
    pub source_topic: String,
    pub message_count: usize,
    pub total_duration_us: u64,
    pub file_path: Option<PathBuf>,
}

/// Live progress snapshot emitted during replay.
#[derive(Debug, Clone)]
pub struct ReplayProgress {
    pub sent: usize,
    pub total: usize,
    pub elapsed_us: u64,
    pub total_duration_us: u64,
    pub max_drift_ms: u64,
    pub drift_warning: bool,
}

/// Commands sent from UI to the Tokio MQTT runtime actor.
#[derive(Debug, Clone)]
pub enum CoreCommand {
    Connect {
        profile: ConnectionProfile,
        password: Option<String>,
    },
    Disconnect,
    Subscribe {
        topic: String,
        qos: QoSLevel,
    },
    Unsubscribe {
        topic: String,
    },
    Publish {
        topic: String,
        payload: Vec<u8>,
        qos: QoSLevel,
        retain: bool,
    },
    StartRecording {
        topic: String,
    },
    StopRecording,
    StartReplay {
        recording: recording::RecordingFile,
        target_topic_override: Option<String>,
    },
    StopReplay,
}

/// Events emitted from the Tokio MQTT runtime actor to the UI.
#[derive(Debug, Clone)]
pub enum CoreEvent {
    StatusChanged(ConnectionStatus),
    Subscribed {
        topic: String,
        qos: QoSLevel,
    },
    Unsubscribed {
        topic: String,
    },
    Message(MqttMessage),
    RecordingStarted {
        topic: String,
    },
    RecordingTick {
        topic: String,
        count: usize,
        elapsed_us: u64,
    },
    RecordingFinished {
        file: recording::RecordingFile,
        stopped_by_disconnect: bool,
    },
    ReplayStarted {
        total: usize,
        total_duration_us: u64,
        target_topic: String,
    },
    ReplayProgress(ReplayProgress),
    ReplayFinished {
        sent: usize,
        aborted_reason: Option<String>,
    },
    Error(String),
}
