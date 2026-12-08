use crate::core::recorder::TopicRecorder;
use crate::core::replayer::{emit_event, spawn_replay, ReplayHandle};
use crate::core::{
    ConnectionProfile, ConnectionStatus, CoreCommand, CoreEvent, MessageDirection, MqttMessage,
    QoSLevel,
};
use chrono::Local;
use rumqttc::{Event, Packet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const MAX_MQTT_PACKET_SIZE: usize = 10 * 1024 * 1024;
const RECORDING_TICK_INTERVAL: Duration = Duration::from_millis(50);
const RECONNECT_SCHEDULE_SECS: [u64; 5] = [1, 2, 4, 8, 15];

/// Thread-safe handle to the background Tokio MQTT actor runtime.
pub struct MqttRuntime {
    cmd_tx: mpsc::UnboundedSender<CoreCommand>,
    event_rx: mpsc::UnboundedReceiver<CoreEvent>,
    repaint_pending: Arc<AtomicBool>,
}

impl MqttRuntime {
    /// Spawns the MQTT actor loop onto `rt_handle` and returns the UI-facing handle.
    pub fn start(rt_handle: &tokio::runtime::Handle, egui_ctx: egui::Context) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let repaint_pending = Arc::new(AtomicBool::new(false));

        let actor = ActorState {
            conn: None,
            recorder: TopicRecorder::new(),
            last_recording_tick: None,
            active_replay: None,
            msg_id_seq: Arc::new(AtomicU64::new(1)),
            egui_ctx,
            repaint_pending: Arc::clone(&repaint_pending),
            event_tx,
        };

        rt_handle.spawn(run_actor_loop(actor, cmd_rx));

        Self {
            cmd_tx,
            event_rx,
            repaint_pending,
        }
    }

    /// Enqueues a [`CoreCommand`] for asynchronous execution by the MQTT actor.
    pub fn send(&self, cmd: CoreCommand) {
        let _ = self.cmd_tx.send(cmd);
    }

    /// Clears the coalesced repaint flag and drains all pending [`CoreEvent`] items.
    pub fn drain_events(&mut self) -> Vec<CoreEvent> {
        self.repaint_pending.store(false, Ordering::Release);
        let mut events = Vec::new();
        while let Ok(event) = self.event_rx.try_recv() {
            events.push(event);
        }
        events
    }
}

struct ActiveConnection {
    client: rumqttc::AsyncClient,
    eventloop: rumqttc::EventLoop,
    connected: bool,
    reconnect_attempt: u32,
    backoff_until: Option<tokio::time::Instant>,
}

struct ActorState {
    conn: Option<ActiveConnection>,
    recorder: TopicRecorder,
    last_recording_tick: Option<Instant>,
    active_replay: Option<ReplayHandle>,
    msg_id_seq: Arc<AtomicU64>,
    egui_ctx: egui::Context,
    repaint_pending: Arc<AtomicBool>,
    event_tx: mpsc::UnboundedSender<CoreEvent>,
}

impl ActorState {
    fn emit(&self, event: CoreEvent) {
        emit_event(
            &self.event_tx,
            event,
            Some(&self.egui_ctx),
            &self.repaint_pending,
        );
    }

    fn has_active_replay(&mut self) -> bool {
        match self.active_replay.as_ref() {
            Some(handle) if !handle.is_finished() && !handle.is_cancelled() => true,
            Some(_) => {
                self.active_replay = None;
                false
            }
            None => false,
        }
    }

    fn cancel_active_replay(&mut self) {
        if let Some(handle) = self.active_replay.take() {
            if !handle.is_finished() {
                handle.cancel();
            }
        }
    }

    fn stop_recording_if_active(&mut self, stopped_by_disconnect: bool) {
        if let Some(file) = self.recorder.stop() {
            self.last_recording_tick = None;
            self.emit(CoreEvent::RecordingFinished {
                file,
                stopped_by_disconnect,
            });
        }
    }

    async fn disconnect_existing(&mut self) {
        let Some(mut prev) = self.conn.take() else {
            return;
        };
        if prev.connected {
            let _ = tokio::time::timeout(Duration::from_millis(200), prev.client.disconnect()).await;
            let _ = tokio::time::timeout(Duration::from_millis(100), prev.eventloop.poll()).await;
        }
    }

    async fn handle_command(&mut self, cmd: CoreCommand) {
        match cmd {
            CoreCommand::Connect { profile, password } => {
                self.handle_connect(profile, password).await;
            }
            CoreCommand::Disconnect => {
                self.cancel_active_replay();
                self.stop_recording_if_active(true);
                self.disconnect_existing().await;
                self.emit(CoreEvent::StatusChanged(ConnectionStatus::Disconnected));
            }
            CoreCommand::Subscribe { topic, qos } => {
                self.handle_subscribe(topic, qos).await;
            }
            CoreCommand::Unsubscribe { topic } => {
                self.handle_unsubscribe(topic).await;
            }
            CoreCommand::Publish {
                topic,
                payload,
                qos,
                retain,
            } => {
                self.handle_publish(topic, payload, qos, retain).await;
            }
            CoreCommand::StartRecording { topic } => {
                self.handle_start_recording(topic);
            }
            CoreCommand::StopRecording => {
                self.stop_recording_if_active(false);
            }
            CoreCommand::StartReplay {
                recording,
                target_topic_override,
            } => {
                self.handle_start_replay(recording, target_topic_override);
            }
            CoreCommand::StopReplay => {
                self.cancel_active_replay();
            }
        }
    }

    async fn handle_connect(&mut self, profile: ConnectionProfile, password: Option<String>) {
        self.cancel_active_replay();
        self.stop_recording_if_active(true);
        self.disconnect_existing().await;

        let host = profile.host.trim();
        if host.is_empty() {
            let msg = "Host do broker não pode ser vazio".to_string();
            self.emit(CoreEvent::StatusChanged(ConnectionStatus::Error(
                msg.clone(),
            )));
            self.emit(CoreEvent::Error(msg));
            return;
        }

        let client_id = profile.client_id.trim();
        if !profile.clean_session && client_id.is_empty() {
            let msg = "Client ID é obrigatório quando Clean Session está desativado".to_string();
            self.emit(CoreEvent::StatusChanged(ConnectionStatus::Error(
                msg.clone(),
            )));
            self.emit(CoreEvent::Error(msg));
            return;
        }

        let mut opts = rumqttc::MqttOptions::new(client_id, host, profile.port);
        opts.set_max_packet_size(MAX_MQTT_PACKET_SIZE, MAX_MQTT_PACKET_SIZE);
        opts.set_clean_session(profile.clean_session);
        opts.set_keep_alive(Duration::from_secs(profile.keep_alive_secs.max(5) as u64));

        if let Some(user) = profile
            .username
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            opts.set_credentials(user, password.unwrap_or_default());
        }

        let (client, eventloop) = rumqttc::AsyncClient::new(opts, 1024);
        self.conn = Some(ActiveConnection {
            client,
            eventloop,
            connected: false,
            reconnect_attempt: 0,
            backoff_until: None,
        });
        self.emit(CoreEvent::StatusChanged(ConnectionStatus::Connecting));
    }

    async fn handle_subscribe(&mut self, topic: String, qos: QoSLevel) {
        if topic.trim().is_empty() {
            self.emit(CoreEvent::Error(
                "Tópico de inscrição não pode ser vazio".to_string(),
            ));
            return;
        }
        let Some(client) = self.connected_client() else {
            self.emit(CoreEvent::Error(
                "Conecte-se ao broker antes de inscrever em tópicos".to_string(),
            ));
            return;
        };

        match client.subscribe(&topic, qos.into()).await {
            Ok(()) => self.emit(CoreEvent::Subscribed { topic, qos }),
            Err(e) => self.emit(CoreEvent::Error(format!(
                "Falha ao inscrever em '{topic}': {e}"
            ))),
        }
    }

    async fn handle_unsubscribe(&mut self, topic: String) {
        let Some(client) = self.connected_client() else {
            self.emit(CoreEvent::Error(
                "Conecte-se ao broker antes de cancelar inscrição".to_string(),
            ));
            return;
        };

        match client.unsubscribe(&topic).await {
            Ok(()) => self.emit(CoreEvent::Unsubscribed { topic }),
            Err(e) => self.emit(CoreEvent::Error(format!(
                "Falha ao cancelar inscrição de '{topic}': {e}"
            ))),
        }
    }

    async fn handle_publish(
        &mut self,
        topic: String,
        payload: Vec<u8>,
        qos: QoSLevel,
        retain: bool,
    ) {
        let Some(client) = self.connected_client() else {
            self.emit(CoreEvent::Error(
                "Conecte-se ao broker antes de publicar".to_string(),
            ));
            return;
        };

        match client
            .publish(&topic, qos.into(), retain, payload.clone())
            .await
        {
            Ok(()) => {
                let id = self.msg_id_seq.fetch_add(1, Ordering::Relaxed);
                self.emit(CoreEvent::Message(MqttMessage {
                    id,
                    received_at: Local::now(),
                    topic,
                    payload,
                    qos,
                    retain,
                    direction: MessageDirection::ManualOut,
                }));
            }
            Err(e) => self.emit(CoreEvent::Error(format!(
                "Falha ao publicar em '{topic}': {e}"
            ))),
        }
    }

    fn handle_start_recording(&mut self, topic: String) {
        if self.has_active_replay() {
            self.emit(CoreEvent::Error(
                "Não é possível iniciar gravação enquanto um replay está ativo".to_string(),
            ));
            return;
        }
        if self.recorder.is_recording() {
            self.emit(CoreEvent::Error(
                "Já existe uma gravação em andamento".to_string(),
            ));
            return;
        }
        if topic.trim().is_empty() {
            self.emit(CoreEvent::Error(
                "Informe um tópico ou filtro válido para gravar".to_string(),
            ));
            return;
        }

        self.recorder.start(topic.clone());
        self.last_recording_tick = None;
        self.emit(CoreEvent::RecordingStarted { topic });
    }

    fn handle_start_replay(
        &mut self,
        recording: crate::core::recording::RecordingFile,
        target_topic_override: Option<String>,
    ) {
        if self.recorder.is_recording() {
            self.emit(CoreEvent::Error(
                "Não é possível iniciar replay enquanto uma gravação está ativa".to_string(),
            ));
            return;
        }
        if self.has_active_replay() {
            self.emit(CoreEvent::Error(
                "Já existe um replay em execução".to_string(),
            ));
            return;
        }
        let Some(client) = self.connected_client() else {
            self.emit(CoreEvent::Error(
                "Conecte-se ao broker antes de iniciar o replay".to_string(),
            ));
            return;
        };

        let handle = spawn_replay(
            client,
            recording,
            target_topic_override,
            self.event_tx.clone(),
            Some(self.egui_ctx.clone()),
            Arc::clone(&self.repaint_pending),
            Arc::clone(&self.msg_id_seq),
        );
        self.active_replay = Some(handle);
    }

    fn connected_client(&self) -> Option<rumqttc::AsyncClient> {
        self.conn
            .as_ref()
            .filter(|c| c.connected)
            .map(|c| c.client.clone())
    }

    fn handle_poll_result(&mut self, result: Result<Event, rumqttc::ConnectionError>) {
        match result {
            Ok(Event::Incoming(Packet::ConnAck(_))) => {
                if let Some(c) = self.conn.as_mut() {
                    c.connected = true;
                    c.reconnect_attempt = 0;
                    self.emit(CoreEvent::StatusChanged(ConnectionStatus::Connected));
                }
            }
            Ok(Event::Incoming(Packet::Publish(p))) => {
                self.handle_incoming_publish(p);
            }
            Ok(_) => {}
            Err(e) => {
                self.stop_recording_if_active(true);
                self.cancel_active_replay();
                if let Some(c) = self.conn.as_mut() {
                    c.connected = false;
                    c.reconnect_attempt = c.reconnect_attempt.saturating_add(1);
                    let attempt = c.reconnect_attempt;
                    let delay_secs = reconnect_backoff_secs(attempt);
                    c.backoff_until =
                        Some(tokio::time::Instant::now() + Duration::from_secs(delay_secs));
                    self.emit(CoreEvent::StatusChanged(ConnectionStatus::Reconnecting {
                        attempt,
                        last_error: e.to_string(),
                    }));
                }
            }
        }
    }

    fn handle_incoming_publish(&mut self, p: rumqttc::Publish) {
        let qos: QoSLevel = p.qos.into();
        let now_instant = Instant::now();

        if self
            .recorder
            .on_message(&p.topic, &p.payload, qos, p.retain, now_instant)
        {
            let should_emit_tick = self
                .last_recording_tick
                .is_none_or(|prev| now_instant.duration_since(prev) >= RECORDING_TICK_INTERVAL);
            if should_emit_tick {
                self.last_recording_tick = Some(now_instant);
                if let Some(rec_topic) = self.recorder.target_topic() {
                    self.emit(CoreEvent::RecordingTick {
                        topic: rec_topic.to_string(),
                        count: self.recorder.message_count(),
                        elapsed_us: self.recorder.elapsed_us(now_instant),
                    });
                }
            }
        }

        let id = self.msg_id_seq.fetch_add(1, Ordering::Relaxed);
        self.emit(CoreEvent::Message(MqttMessage {
            id,
            received_at: Local::now(),
            topic: p.topic,
            payload: p.payload.to_vec(),
            qos,
            retain: p.retain,
            direction: MessageDirection::Incoming,
        }));
    }
}

fn reconnect_backoff_secs(attempt: u32) -> u64 {
    let idx = attempt.saturating_sub(1) as usize;
    RECONNECT_SCHEDULE_SECS[idx.min(RECONNECT_SCHEDULE_SECS.len() - 1)]
}

async fn run_actor_loop(
    mut state: ActorState,
    mut cmd_rx: mpsc::UnboundedReceiver<CoreCommand>,
) {
    loop {
        let poll_enabled = state.conn.as_ref().is_some_and(|c| c.backoff_until.is_none());
        let backoff_deadline = state.conn.as_ref().and_then(|c| c.backoff_until);

        tokio::select! {
            maybe_cmd = cmd_rx.recv() => {
                let Some(cmd) = maybe_cmd else {
                    state.cancel_active_replay();
                    let _ = state.recorder.stop();
                    state.disconnect_existing().await;
                    break;
                };
                state.handle_command(cmd).await;
            }
            poll_res = async {
                state
                    .conn
                    .as_mut()
                    .expect("guarded by poll_enabled")
                    .eventloop
                    .poll()
                    .await
            }, if poll_enabled => {
                state.handle_poll_result(poll_res);
            }
            _ = async {
                tokio::time::sleep_until(backoff_deadline.expect("guarded by is_some")).await;
            }, if backoff_deadline.is_some() => {
                if let Some(c) = state.conn.as_mut() {
                    c.backoff_until = None;
                    state.emit(CoreEvent::StatusChanged(ConnectionStatus::Connecting));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::recording::{RecordingFile, SCHEMA_VERSION};

    fn empty_recording() -> RecordingFile {
        RecordingFile {
            schema_version: SCHEMA_VERSION,
            recorded_at_utc: "2026-12-08T13:40:00Z".to_string(),
            source_topic: "sensors/test".to_string(),
            message_count: 0,
            total_duration_us: 0,
            messages: Vec::new(),
        }
    }

    #[test]
    fn reconnect_backoff_schedule_caps_at_15_seconds() {
        assert_eq!(reconnect_backoff_secs(1), 1);
        assert_eq!(reconnect_backoff_secs(2), 2);
        assert_eq!(reconnect_backoff_secs(3), 4);
        assert_eq!(reconnect_backoff_secs(4), 8);
        assert_eq!(reconnect_backoff_secs(5), 15);
        assert_eq!(reconnect_backoff_secs(99), 15);
    }

    #[tokio::test]
    async fn recording_and_replay_enforce_mutual_exclusion_and_connection_guard() {
        let mut runtime = MqttRuntime::start(&tokio::runtime::Handle::current(), egui::Context::default());

        // StartReplay while disconnected should emit CoreEvent::Error.
        runtime.send(CoreCommand::StartReplay {
            recording: empty_recording(),
            target_topic_override: None,
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        let events = runtime.drain_events();
        assert!(events.iter().any(|e| matches!(e, CoreEvent::Error(_))));

        // StartRecording -> StartReplay must reject StartReplay due to active recording.
        runtime.send(CoreCommand::StartRecording {
            topic: "sensors/#".to_string(),
        });
        runtime.send(CoreCommand::StartReplay {
            recording: empty_recording(),
            target_topic_override: None,
        });
        runtime.send(CoreCommand::StopRecording);
        tokio::time::sleep(Duration::from_millis(20)).await;

        let events = runtime.drain_events();
        assert!(events
            .iter()
            .any(|e| matches!(e, CoreEvent::RecordingStarted { topic } if topic == "sensors/#")));
        assert!(events.iter().any(|e| matches!(e, CoreEvent::Error(_))));
        assert!(events.iter().any(|e| matches!(
            e,
            CoreEvent::RecordingFinished {
                stopped_by_disconnect: false,
                ..
            }
        )));
    }
}
