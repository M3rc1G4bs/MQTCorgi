use crate::core::recording::{RecordedMessage, RecordingFile, SCHEMA_VERSION};
use crate::core::QoSLevel;
use std::time::Instant;

/// Matches an MQTT topic name against an MQTT 3.1.1 subscription filter.
///
/// Supports single-level (`+`) and trailing multi-level (`#`) wildcards and enforces
/// the MQTT 3.1.1 `$`-prefixed system topic rule (wildcard filters that do not start
/// with `$` do not match `$`-prefixed topics).
pub fn topic_matches_filter(filter: &str, topic: &str) -> bool {
    if filter.is_empty() || topic.is_empty() {
        return false;
    }
    if topic.starts_with('$') && !filter.starts_with('$') {
        return false;
    }

    let filter_levels: Vec<&str> = filter.split('/').collect();
    let topic_levels: Vec<&str> = topic.split('/').collect();

    for (idx, &f_level) in filter_levels.iter().enumerate() {
        if f_level == "#" {
            return idx + 1 == filter_levels.len();
        }
        if f_level.len() > 1 && (f_level.contains('+') || f_level.contains('#')) {
            return false;
        }
        let Some(&t_level) = topic_levels.get(idx) else {
            return false;
        };
        if f_level != "+" && f_level != t_level {
            return false;
        }
    }

    filter_levels.len() == topic_levels.len()
}

/// Captures incoming MQTT messages matching a target topic filter with microsecond offsets
/// anchored at the first captured message (`t = 0`).
#[derive(Debug, Default)]
pub struct TopicRecorder {
    active: bool,
    target_topic: Option<String>,
    first_msg_at: Option<Instant>,
    messages: Vec<RecordedMessage>,
}

impl TopicRecorder {
    /// Creates an idle [`TopicRecorder`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if a recording session is currently active.
    pub fn is_recording(&self) -> bool {
        self.active
    }

    /// Returns the active target topic filter, if currently recording.
    pub fn target_topic(&self) -> Option<&str> {
        self.target_topic.as_deref()
    }

    /// Returns the number of messages captured in the current session.
    pub fn message_count(&self) -> usize {
        self.messages.len()
    }

    /// Returns microseconds elapsed since the first captured message, or `0` if idle or no
    /// matching message has arrived yet.
    pub fn elapsed_us(&self, now: Instant) -> u64 {
        match self.first_msg_at {
            Some(first_at) if self.active => {
                now.saturating_duration_since(first_at).as_micros() as u64
            }
            _ => 0,
        }
    }

    /// Starts (or restarts) a recording session for the given topic filter.
    pub fn start(&mut self, topic: String) {
        self.active = true;
        self.target_topic = Some(topic);
        self.first_msg_at = None;
        self.messages.clear();
    }

    /// Processes an incoming message and records it if recording is active and the topic matches.
    ///
    /// Returns `true` when the message matched and was captured.
    pub fn on_message(
        &mut self,
        topic: &str,
        payload: &[u8],
        qos: QoSLevel,
        retain: bool,
        now: Instant,
    ) -> bool {
        if !self.active {
            return false;
        }
        let Some(target) = self.target_topic.as_deref() else {
            return false;
        };
        if !topic_matches_filter(target, topic) {
            return false;
        }

        let first_at = *self.first_msg_at.get_or_insert(now);
        let offset_us = now.saturating_duration_since(first_at).as_micros() as u64;
        self.messages
            .push(RecordedMessage::from_bytes(offset_us, topic, qos, retain, payload));
        true
    }

    /// Stops the active recording session and returns the captured [`RecordingFile`].
    ///
    /// Returns `None` if no recording was active. Resets the recorder to idle.
    pub fn stop(&mut self) -> Option<RecordingFile> {
        if !self.active {
            return None;
        }

        self.active = false;
        self.first_msg_at = None;
        let source_topic = self.target_topic.take().unwrap_or_default();
        let messages = std::mem::take(&mut self.messages);
        let message_count = messages.len();
        let total_duration_us = messages.last().map_or(0, |m| m.offset_us);

        Some(RecordingFile {
            schema_version: SCHEMA_VERSION,
            recorded_at_utc: chrono::Utc::now().to_rfc3339(),
            source_topic,
            message_count,
            total_duration_us,
            messages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn topic_filter_matching_rules() {
        // Exact matches
        assert!(topic_matches_filter("sensors/temp", "sensors/temp"));
        assert!(!topic_matches_filter("sensors/temp", "sensors/humidity"));

        // Single-level '+' wildcard
        assert!(topic_matches_filter("sensors/+/temp", "sensors/room1/temp"));
        assert!(!topic_matches_filter("sensors/+/temp", "sensors/room1/a/temp"));
        assert!(topic_matches_filter("/+", "/a"));
        assert!(!topic_matches_filter("+", "/a"));

        // Multi-level '#' wildcard (including parent level per MQTT 3.1.1)
        assert!(topic_matches_filter("sensors/#", "sensors"));
        assert!(topic_matches_filter("sensors/#", "sensors/"));
        assert!(topic_matches_filter("sensors/#", "sensors/room1/temp"));
        assert!(!topic_matches_filter("sensors/#/temp", "sensors/room1/temp"));

        // '$' system topic protection
        assert!(!topic_matches_filter("#", "$SYS/broker/uptime"));
        assert!(!topic_matches_filter("+/broker/uptime", "$SYS/broker/uptime"));
        assert!(topic_matches_filter("$SYS/#", "$SYS/broker/uptime"));
    }

    #[test]
    fn t0_anchoring_on_first_message_and_stop_retains_messages() {
        let mut recorder = TopicRecorder::new();
        assert!(!recorder.is_recording());
        assert!(recorder.stop().is_none());

        let t_start = Instant::now();
        recorder.start("devices/+/telemetry".to_string());
        assert!(recorder.is_recording());
        assert_eq!(recorder.target_topic(), Some("devices/+/telemetry"));
        assert_eq!(recorder.elapsed_us(t_start + Duration::from_secs(5)), 0);

        // Non-matching message must not anchor t=0 or increment count.
        assert!(!recorder.on_message(
            "other/topic",
            b"ignored",
            QoSLevel::AtMostOnce,
            false,
            t_start + Duration::from_millis(100),
        ));
        assert_eq!(recorder.message_count(), 0);
        assert_eq!(recorder.elapsed_us(t_start + Duration::from_millis(200)), 0);

        // First matching message anchors t=0 even if wall time passed since start().
        let t_first = t_start + Duration::from_millis(500);
        assert!(recorder.on_message(
            "devices/corgi1/telemetry",
            b"first",
            QoSLevel::AtLeastOnce,
            true,
            t_first,
        ));
        assert_eq!(recorder.message_count(), 1);
        assert_eq!(recorder.elapsed_us(t_first + Duration::from_millis(40)), 40_000);

        // Subsequent matching message offset is relative to t_first.
        let t_second = t_first + Duration::from_millis(250);
        assert!(recorder.on_message(
            "devices/corgi2/telemetry",
            b"second",
            QoSLevel::AtMostOnce,
            false,
            t_second,
        ));
        assert_eq!(recorder.message_count(), 2);

        let file = recorder.stop().expect("stop should return RecordingFile");
        assert!(!recorder.is_recording());
        assert_eq!(recorder.message_count(), 0);
        assert!(recorder.target_topic().is_none());

        assert_eq!(file.schema_version, SCHEMA_VERSION);
        assert_eq!(file.source_topic, "devices/+/telemetry");
        assert_eq!(file.message_count, 2);
        assert_eq!(file.total_duration_us, 250_000);
        assert_eq!(file.messages.len(), 2);
        assert_eq!(file.messages[0].offset_us, 0);
        assert_eq!(file.messages[0].payload, "first");
        assert_eq!(file.messages[1].offset_us, 250_000);
        assert_eq!(file.messages[1].payload, "second");
    }

    #[test]
    fn stop_with_zero_messages_returns_empty_recording_cleanly() {
        let mut recorder = TopicRecorder::new();
        recorder.start("empty/#".to_string());
        let file = recorder.stop().expect("should still produce RecordingFile");
        assert_eq!(file.message_count, 0);
        assert_eq!(file.total_duration_us, 0);
        assert!(file.messages.is_empty());
        assert!(!recorder.is_recording());
    }
}
