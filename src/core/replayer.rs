use crate::core::recording::RecordingFile;
use crate::core::timer::HighResTimerGuard;
use crate::core::{CoreEvent, MessageDirection, MqttMessage, ReplayProgress};
use chrono::Local;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};

/// Handle used by the runtime actor to observe or cancel an active replay task.
#[derive(Debug, Clone)]
pub struct ReplayHandle {
    cancel_tx: watch::Sender<bool>,
}

impl ReplayHandle {
    /// Signals the replay task to abort as soon as possible.
    pub fn cancel(&self) {
        let _ = self.cancel_tx.send(true);
    }

    /// Returns `true` if cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        *self.cancel_tx.borrow()
    }

    /// Returns `true` once the spawned replay task has exited and dropped its receiver.
    pub(crate) fn is_finished(&self) -> bool {
        self.cancel_tx.is_closed()
    }
}

/// Requests a coalesced egui repaint (at most one scheduled per 20 ms window).
pub(crate) fn request_coalesced_repaint(
    egui_ctx: Option<&egui::Context>,
    repaint_pending: &AtomicBool,
) {
    if let Some(ctx) = egui_ctx {
        if !repaint_pending.swap(true, Ordering::AcqRel) {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
    }
}

/// Sends a [`CoreEvent`] to the UI channel and schedules a coalesced repaint.
pub(crate) fn emit_event(
    event_tx: &mpsc::UnboundedSender<CoreEvent>,
    event: CoreEvent,
    egui_ctx: Option<&egui::Context>,
    repaint_pending: &AtomicBool,
) {
    let _ = event_tx.send(event);
    request_coalesced_repaint(egui_ctx, repaint_pending);
}

/// Computes the target wakeup instant for a message offset relative to `replay_start`.
pub(crate) fn compute_deadline(
    replay_start: tokio::time::Instant,
    offset_us: u64,
) -> tokio::time::Instant {
    replay_start + Duration::from_micros(offset_us)
}

/// Spawns an asynchronous replay task that publishes recorded messages preserving their
/// original microsecond offsets relative to `t = 0`.
pub fn spawn_replay(
    client: rumqttc::AsyncClient,
    recording: RecordingFile,
    target_topic_override: Option<String>,
    event_tx: mpsc::UnboundedSender<CoreEvent>,
    egui_ctx: Option<egui::Context>,
    repaint_pending: Arc<AtomicBool>,
    msg_id_seq: Arc<AtomicU64>,
) -> ReplayHandle {
    let (cancel_tx, mut cancel_rx) = watch::channel(false);

    tokio::spawn(async move {
        let _timer = HighResTimerGuard::acquire();

        let override_topic = target_topic_override.and_then(|t| {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });

        let display_target_topic = override_topic
            .clone()
            .unwrap_or_else(|| recording.source_topic.clone());

        let total = recording.messages.len();
        emit_event(
            &event_tx,
            CoreEvent::ReplayStarted {
                total,
                total_duration_us: recording.total_duration_us,
                target_topic: display_target_topic,
            },
            egui_ctx.as_ref(),
            &repaint_pending,
        );

        if recording.messages.is_empty() {
            emit_event(
                &event_tx,
                CoreEvent::ReplayFinished {
                    sent: 0,
                    aborted_reason: None,
                },
                egui_ctx.as_ref(),
                &repaint_pending,
            );
            return;
        }

        let replay_start = tokio::time::Instant::now();
        let mut sent = 0usize;
        let mut max_drift_ms = 0u64;

        for msg in &recording.messages {
            let deadline = compute_deadline(replay_start, msg.offset_us);
            if wait_until_or_cancel(deadline, &mut cancel_rx).await {
                emit_event(
                    &event_tx,
                    CoreEvent::ReplayFinished {
                        sent,
                        aborted_reason: Some("Replay interrompido".to_string()),
                    },
                    egui_ctx.as_ref(),
                    &repaint_pending,
                );
                return;
            }

            let wakeup_now = tokio::time::Instant::now();
            let drift_ms = wakeup_now.saturating_duration_since(deadline).as_millis() as u64;
            max_drift_ms = max_drift_ms.max(drift_ms);
            let drift_warning = max_drift_ms > 25;

            let bytes = match msg.to_bytes() {
                Ok(b) => b,
                Err(e) => {
                    emit_event(
                        &event_tx,
                        CoreEvent::ReplayFinished {
                            sent,
                            aborted_reason: Some(format!("Erro ao decodificar payload: {e}")),
                        },
                        egui_ctx.as_ref(),
                        &repaint_pending,
                    );
                    return;
                }
            };

            let topic = override_topic
                .as_ref()
                .cloned()
                .unwrap_or_else(|| msg.topic.clone());

            if let Err(e) = client
                .publish(&topic, msg.qos.into(), msg.retain, bytes.clone())
                .await
            {
                emit_event(
                    &event_tx,
                    CoreEvent::ReplayFinished {
                        sent,
                        aborted_reason: Some(format!("Falha ao publicar no replay: {e}")),
                    },
                    egui_ctx.as_ref(),
                    &repaint_pending,
                );
                return;
            }

            sent += 1;
            let id = msg_id_seq.fetch_add(1, Ordering::Relaxed);
            let _ = event_tx.send(CoreEvent::Message(MqttMessage {
                id,
                received_at: Local::now(),
                topic,
                payload: bytes,
                qos: msg.qos,
                retain: msg.retain,
                direction: MessageDirection::ReplayOut,
            }));

            let elapsed_us = tokio::time::Instant::now()
                .saturating_duration_since(replay_start)
                .as_micros() as u64;
            let _ = event_tx.send(CoreEvent::ReplayProgress(ReplayProgress {
                sent,
                total,
                elapsed_us,
                total_duration_us: recording.total_duration_us,
                max_drift_ms,
                drift_warning,
            }));
            request_coalesced_repaint(egui_ctx.as_ref(), &repaint_pending);
        }

        emit_event(
            &event_tx,
            CoreEvent::ReplayFinished {
                sent,
                aborted_reason: None,
            },
            egui_ctx.as_ref(),
            &repaint_pending,
        );
    });

    ReplayHandle { cancel_tx }
}

async fn wait_until_or_cancel(
    deadline: tokio::time::Instant,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    if *cancel_rx.borrow() {
        return true;
    }

    let sleep = tokio::time::sleep_until(deadline);
    tokio::pin!(sleep);

    loop {
        tokio::select! {
            biased;
            res = cancel_rx.changed() => {
                match res {
                    Ok(()) => {
                        if *cancel_rx.borrow() {
                            return true;
                        }
                    }
                    Err(_) => {
                        // Sender was dropped without cancelling; finish waiting for deadline.
                        sleep.await;
                        return false;
                    }
                }
            }
            _ = &mut sleep => {
                return *cancel_rx.borrow();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::recording::{RecordedMessage, SCHEMA_VERSION};
    use crate::core::QoSLevel;

    #[test]
    fn deadline_offset_calculation_is_exact_in_microseconds() {
        let start = tokio::time::Instant::now();
        let d0 = compute_deadline(start, 0);
        let d1 = compute_deadline(start, 125_450);
        assert_eq!(d0.duration_since(start), Duration::ZERO);
        assert_eq!(d1.duration_since(start), Duration::from_micros(125_450));
    }

    #[tokio::test]
    async fn replay_can_be_cancelled_mid_stream() {
        let opts = rumqttc::MqttOptions::new("replay-test", "127.0.0.1", 1883);
        let (client, _eventloop) = rumqttc::AsyncClient::new(opts, 16);

        let recording = RecordingFile {
            schema_version: SCHEMA_VERSION,
            recorded_at_utc: "2026-12-08T13:40:00Z".to_string(),
            source_topic: "sensors/temp".to_string(),
            message_count: 2,
            total_duration_us: 5_000_000,
            messages: vec![
                RecordedMessage::from_bytes(0, "sensors/temp", QoSLevel::AtMostOnce, false, b"one"),
                RecordedMessage::from_bytes(
                    5_000_000,
                    "sensors/temp",
                    QoSLevel::AtMostOnce,
                    false,
                    b"two",
                ),
            ],
        };

        let (event_tx, mut event_rx) = mpsc::unbounded_channel();
        let repaint_pending = Arc::new(AtomicBool::new(false));
        let msg_id_seq = Arc::new(AtomicU64::new(1));

        let handle = spawn_replay(
            client,
            recording,
            Some("override/topic".to_string()),
            event_tx,
            None,
            repaint_pending,
            msg_id_seq,
        );

        assert!(!handle.is_cancelled());

        // Wait for the first message (offset 0) and progress event before cancelling.
        let mut saw_started = false;
        let mut saw_first_msg = false;
        while !saw_first_msg {
            let ev = tokio::time::timeout(Duration::from_secs(2), event_rx.recv())
                .await
                .expect("timed out waiting for replay event")
                .expect("event channel closed");
            match ev {
                CoreEvent::ReplayStarted {
                    total,
                    target_topic,
                    ..
                } => {
                    saw_started = true;
                    assert_eq!(total, 2);
                    assert_eq!(target_topic, "override/topic");
                }
                CoreEvent::Message(msg) => {
                    saw_first_msg = true;
                    assert_eq!(msg.topic, "override/topic");
                    assert_eq!(msg.payload, b"one");
                    assert_eq!(msg.direction, MessageDirection::ReplayOut);
                }
                _ => {}
            }
        }
        assert!(saw_started);

        handle.cancel();
        assert!(handle.is_cancelled());

        let finished = tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                match event_rx.recv().await {
                    Some(CoreEvent::ReplayFinished {
                        sent,
                        aborted_reason,
                    }) => break (sent, aborted_reason),
                    Some(_) => continue,
                    None => panic!("event channel closed before ReplayFinished"),
                }
            }
        })
        .await
        .expect("cancel should abort sleep promptly without waiting 5 seconds");

        assert_eq!(finished.0, 1);
        assert!(finished.1.is_some());
    }
}
