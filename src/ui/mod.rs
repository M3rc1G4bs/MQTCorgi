pub mod message_feed;
pub mod publisher;
pub mod replay_bar;
pub mod sidebar;
pub mod subscriptions;

use crate::core::mqtt_actor::MqttRuntime;
use crate::core::recording::{save_to_path, RecordingFile};
use crate::core::{ConnectionStatus, CoreCommand, CoreEvent, QoSLevel};
use crate::theme::ThemePalette;
use egui::{Color32, RichText};
use message_feed::MessageFeedState;
use publisher::PublisherState;
use replay_bar::ReplayBarState;
use sidebar::{SidebarAction, SidebarState};
use subscriptions::SubscriptionsState;

struct PendingRecording {
    file: RecordingFile,
    stopped_by_disconnect: bool,
    auto_prompted: bool,
}

/// Top-level `eframe` application coordinating MQTT runtime events and UI panels.
pub struct MqtCorgiApp {
    runtime: MqttRuntime,
    palette: ThemePalette,
    connection_status: ConnectionStatus,
    sidebar: SidebarState,
    subscriptions: SubscriptionsState,
    publisher: PublisherState,
    replay_bar: ReplayBarState,
    message_feed: MessageFeedState,
    pending_recording: Option<PendingRecording>,
    banner_error: Option<String>,
    banner_info: Option<String>,
}

impl MqtCorgiApp {
    /// Creates the application state with an active `MqttRuntime` and resolved theme palette.
    pub fn new(runtime: MqttRuntime, palette: ThemePalette) -> Self {
        let mut sidebar = SidebarState::new();
        let banner_error = sidebar.take_startup_error();
        Self {
            runtime,
            palette,
            connection_status: ConnectionStatus::Disconnected,
            sidebar,
            subscriptions: SubscriptionsState::default(),
            publisher: PublisherState::default(),
            replay_bar: ReplayBarState::default(),
            message_feed: MessageFeedState::default(),
            pending_recording: None,
            banner_error,
            banner_info: None,
        }
    }

    fn process_runtime_events(&mut self) {
        for event in self.runtime.drain_events() {
            match event {
                CoreEvent::StatusChanged(status) => {
                    let is_down = matches!(
                        status,
                        ConnectionStatus::Disconnected | ConnectionStatus::Error(_)
                    );
                    match &status {
                        ConnectionStatus::Connected => {
                            self.banner_error = None;
                        }
                        ConnectionStatus::Reconnecting {
                            attempt,
                            last_error,
                        } => {
                            self.banner_error = Some(format!(
                                "Falha na conexão (tentativa #{attempt}): {last_error}"
                            ));
                        }
                        ConnectionStatus::Error(err) => {
                            self.banner_error = Some(err.clone());
                        }
                        _ => {}
                    }
                    if is_down {
                        self.subscriptions.active_topics.clear();
                        self.subscriptions.on_recording_finished();
                        self.replay_bar.is_replaying = false;
                        if matches!(status, ConnectionStatus::Disconnected) {
                            self.sidebar.active_profile_id = None;
                        }
                    }
                    self.connection_status = status;
                }
                CoreEvent::Subscribed { topic, qos } => {
                    self.subscriptions.on_subscribed(topic, qos);
                }
                CoreEvent::Unsubscribed { topic } => {
                    self.subscriptions.on_unsubscribed(&topic);
                }
                CoreEvent::Message(msg) => {
                    self.message_feed.push_message(msg);
                }
                CoreEvent::RecordingStarted { topic } => {
                    self.subscriptions.on_recording_started(topic);
                }
                CoreEvent::RecordingTick {
                    topic,
                    count,
                    elapsed_us,
                } => {
                    self.subscriptions
                        .on_recording_tick(&topic, count, elapsed_us);
                }
                CoreEvent::RecordingFinished {
                    file,
                    stopped_by_disconnect,
                } => {
                    self.subscriptions.on_recording_finished();
                    self.handle_recording_finished(file, stopped_by_disconnect);
                }
                CoreEvent::ReplayStarted {
                    total,
                    total_duration_us,
                    target_topic,
                } => {
                    self.replay_bar
                        .on_replay_started(total, total_duration_us, target_topic);
                }
                CoreEvent::ReplayProgress(progress) => {
                    self.replay_bar.on_replay_progress(progress);
                }
                CoreEvent::ReplayFinished {
                    sent,
                    aborted_reason,
                } => {
                    if let Some(ref reason) = aborted_reason {
                        self.banner_error = Some(format!("Replay abortado: {reason}"));
                    }
                    self.replay_bar.on_replay_finished(sent, aborted_reason);
                }
                CoreEvent::Error(msg) => {
                    self.banner_error = Some(msg);
                }
            }
        }
    }

    fn handle_recording_finished(&mut self, file: RecordingFile, stopped_by_disconnect: bool) {
        if file.messages.is_empty() {
            if stopped_by_disconnect {
                self.banner_error = Some(
                    "Conexão perdida durante a gravação (nenhuma mensagem foi capturada)."
                        .to_string(),
                );
            } else {
                self.banner_info =
                    Some("Gravação encerrada sem mensagens capturadas.".to_string());
            }
            return;
        }

        self.pending_recording = Some(PendingRecording {
            file,
            stopped_by_disconnect,
            auto_prompted: false,
        });
    }

    fn prompt_save_pending_recording(&mut self) {
        let Some(pending) = self.pending_recording.as_ref() else {
            return;
        };
        let default_name = suggest_recording_filename(&pending.file.source_topic);
        let chosen = rfd::FileDialog::new()
            .add_filter("JSON", &["json"])
            .set_file_name(&default_name)
            .save_file();

        let Some(path) = chosen else {
            if let Some(p) = self.pending_recording.as_mut() {
                p.auto_prompted = true;
            }
            return;
        };

        let Some(pending) = self.pending_recording.take() else {
            return;
        };
        match save_to_path(&pending.file, &path) {
            Ok(()) => {
                self.banner_info = Some(format!(
                    "Gravação salva ({} mensagens) em {}.",
                    pending.file.message_count,
                    path.display()
                ));
                self.replay_bar.load_file(path);
            }
            Err(err) => {
                self.banner_error = Some(format!("Falha ao salvar gravação: {err}"));
                self.pending_recording = Some(PendingRecording {
                    file: pending.file,
                    stopped_by_disconnect: pending.stopped_by_disconnect,
                    auto_prompted: true,
                });
            }
        }
    }

    fn render_top_bar(&self, ctx: &egui::Context) {
        let p = &self.palette;
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::new()
                    .fill(p.bg_panel)
                    .stroke(egui::Stroke::new(1.0, p.border_subtle))
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Image::new(egui::ImageSource::Bytes {
                            uri: "bytes://corgi_mascot.svg".into(),
                            bytes: include_bytes!("../../assets/corgi_mascot.svg")
                                .as_slice()
                                .into(),
                        })
                        .fit_to_exact_size(egui::vec2(32.0, 32.0)),
                    );

                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("MQTCorgi")
                                    .size(18.0)
                                    .strong()
                                    .color(p.corgi_accent),
                            );
                            if let Some(profile_name) = self.sidebar.active_profile_name() {
                                ui.label(
                                    RichText::new(format!("•  {profile_name}"))
                                        .color(p.text_secondary),
                                );
                            }
                        });
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (status_label, status_color) =
                            connection_status_badge(&self.connection_status, p);
                        let badge_resp = pill_badge(ui, &status_label, p.bg_base, status_color);
                        match &self.connection_status {
                            ConnectionStatus::Reconnecting { last_error, .. } => {
                                badge_resp.on_hover_text(last_error);
                            }
                            ConnectionStatus::Error(err) => {
                                badge_resp.on_hover_text(err);
                            }
                            _ => {}
                        }

                        if let Some(rec_topic) = &self.subscriptions.recording_topic {
                            pill_badge(
                                ui,
                                &format!(
                                    "REC: {} ({})",
                                    rec_topic, self.subscriptions.recording_count
                                ),
                                p.bg_base,
                                p.status_error,
                            );
                        } else if self.replay_bar.is_replaying {
                            let label = if let Some(prog) = &self.replay_bar.progress {
                                format!("Reproduzindo {}/{}", prog.sent, prog.total)
                            } else {
                                "Reproduzindo".to_string()
                            };
                            pill_badge(ui, &label, p.bg_base, p.badge_replay_out);
                        }
                    });
                });
            });
    }

    fn render_banners(&mut self, ctx: &egui::Context) {
        let p = self.palette;

        if let Some(err) = self.banner_error.clone() {
            egui::TopBottomPanel::top("error_banner")
                .frame(
                    egui::Frame::new()
                        .fill(p.status_error.gamma_multiply(0.18))
                        .stroke(egui::Stroke::new(1.0, p.status_error))
                        .inner_margin(egui::Margin::symmetric(12, 6)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Erro: {err}")).color(p.status_error));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Dispensar").clicked() {
                                self.banner_error = None;
                            }
                        });
                    });
                });
        }

        if let Some(info) = self.banner_info.clone() {
            egui::TopBottomPanel::top("info_banner")
                .frame(
                    egui::Frame::new()
                        .fill(p.status_connected.gamma_multiply(0.14))
                        .stroke(egui::Stroke::new(1.0, p.status_connected))
                        .inner_margin(egui::Margin::symmetric(12, 6)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(info).color(p.status_connected));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Fechar").clicked() {
                                self.banner_info = None;
                            }
                        });
                    });
                });
        }

        if let Some(pending) = &self.pending_recording {
            let count = pending.file.message_count;
            let topic = pending.file.source_topic.clone();
            let disconnected = pending.stopped_by_disconnect;
            let accent = if disconnected {
                p.status_warning
            } else {
                p.corgi_accent
            };

            let mut save_now = false;
            let mut discard_now = false;

            egui::TopBottomPanel::top("pending_recording_banner")
                .frame(
                    egui::Frame::new()
                        .fill(accent.gamma_multiply(0.16))
                        .stroke(egui::Stroke::new(1.0, accent))
                        .inner_margin(egui::Margin::symmetric(12, 6)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let msg = if disconnected {
                            format!(
                                "Conexão perdida durante a gravação! {count} mensagens de '{topic}' estão prontas para salvar."
                            )
                        } else {
                            format!(
                                "Gravação não salva: {count} mensagens capturadas em '{topic}'."
                            )
                        };
                        ui.label(RichText::new(msg).color(accent).strong());

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Descartar").clicked() {
                                discard_now = true;
                            }
                            let save_btn = egui::Button::new(
                                RichText::new("Salvar JSON...").color(p.bg_base).strong(),
                            )
                            .fill(accent);
                            if ui.add(save_btn).clicked() {
                                save_now = true;
                            }
                        });
                    });
                });

            if discard_now {
                self.pending_recording = None;
            } else if save_now {
                self.prompt_save_pending_recording();
            }
        }
    }
}

impl eframe::App for MqtCorgiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.process_runtime_events();

        if let Some(pending) = &self.pending_recording {
            if !pending.stopped_by_disconnect && !pending.auto_prompted {
                self.prompt_save_pending_recording();
            }
        }

        let is_connected = matches!(self.connection_status, ConnectionStatus::Connected);
        let is_recording = self.subscriptions.is_recording();
        let is_replaying = self.replay_bar.is_replaying;
        let palette = self.palette;

        self.render_top_bar(ctx);
        self.render_banners(ctx);

        egui::SidePanel::left("sidebar_panel")
            .resizable(true)
            .default_width(250.0)
            .width_range(210.0..=340.0)
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(egui::Stroke::new(1.0, palette.border_subtle))
                    .inner_margin(10),
            )
            .show(ctx, |ui| {
                let actions = self.sidebar.ui(ui, &palette, &self.connection_status);
                self.dispatch_sidebar_actions(actions);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_base)
                    .inner_margin(10),
            )
            .show(ctx, |ui| {
                if let Some(cmd) = self
                    .replay_bar
                    .ui(ui, &palette, is_connected, is_recording)
                {
                    self.runtime.send(cmd);
                }

                ui.add_space(8.0);
                let spacing = ui.spacing().item_spacing.x;
                let avail_w = ui.available_width();
                let left_w = ((avail_w - spacing) * 0.44).clamp(240.0, (avail_w - spacing - 240.0).max(240.0));
                let right_w = (avail_w - left_w - spacing).max(240.0);
                let upper_h = 205.0;

                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(left_w, upper_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::new()
                                .fill(palette.bg_panel)
                                .stroke(egui::Stroke::new(1.0, palette.border_subtle))
                                .corner_radius(6)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.set_height(ui.available_height());
                                    for cmd in self.subscriptions.ui(
                                        ui,
                                        &palette,
                                        is_connected,
                                        is_replaying,
                                    ) {
                                        self.runtime.send(cmd);
                                    }
                                });
                        },
                    );

                    ui.allocate_ui_with_layout(
                        egui::vec2(right_w, upper_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::Frame::new()
                                .fill(palette.bg_panel)
                                .stroke(egui::Stroke::new(1.0, palette.border_subtle))
                                .corner_radius(6)
                                .inner_margin(8)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.set_height(ui.available_height());
                                    if let Some(cmd) = self.publisher.ui(ui, &palette, is_connected) {
                                        self.runtime.send(cmd);
                                    }
                                });
                        },
                    );
                });

                ui.add_space(8.0);
                self.message_feed.ui(ui, &palette);
            });

        let modal_actions = self.sidebar.modal_ui(ctx, &palette);
        self.dispatch_sidebar_actions(modal_actions);
    }
}

impl MqtCorgiApp {
    fn dispatch_sidebar_actions(&mut self, actions: Vec<SidebarAction>) {
        for action in actions {
            match action {
                SidebarAction::Connect { profile, password } => {
                    self.banner_error = None;
                    self.connection_status = ConnectionStatus::Connecting;
                    self.runtime.send(CoreCommand::Connect { profile, password });
                }
                SidebarAction::Disconnect => {
                    self.runtime.send(CoreCommand::Disconnect);
                }
                SidebarAction::Error(err) => {
                    self.banner_error = Some(err);
                }
                SidebarAction::Info(info) => {
                    self.banner_info = Some(info);
                }
            }
        }
    }
}

fn connection_status_badge(status: &ConnectionStatus, palette: &ThemePalette) -> (String, Color32) {
    match status {
        ConnectionStatus::Disconnected => ("Desconectado".to_string(), palette.text_muted),
        ConnectionStatus::Connecting => ("Conectando...".to_string(), palette.status_warning),
        ConnectionStatus::Connected => ("Conectado".to_string(), palette.status_connected),
        ConnectionStatus::Reconnecting { attempt, .. } => (
            format!("Reconectando (#{attempt})"),
            palette.status_warning,
        ),
        ConnectionStatus::Error(_) => ("Erro de conexão".to_string(), palette.status_error),
    }
}

fn suggest_recording_filename(source_topic: &str) -> String {
    let sanitized: String = source_topic
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('_');
    if trimmed.is_empty() {
        "rfid_recording.json".to_string()
    } else {
        format!("{trimmed}_recording.json")
    }
}

pub(crate) fn pill_badge(
    ui: &mut egui::Ui,
    text: &str,
    fg: Color32,
    bg: Color32,
) -> egui::Response {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).small().strong().color(fg));
        })
        .response
}

pub(crate) fn paint_dot(ui: &mut egui::Ui, radius: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(radius * 2.0, radius * 2.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), radius, color);
}

pub(crate) fn qos_selector(ui: &mut egui::Ui, id_salt: &str, qos: &mut QoSLevel) {
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(qos.label())
        .width(72.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(qos, QoSLevel::AtMostOnce, QoSLevel::AtMostOnce.label());
            ui.selectable_value(qos, QoSLevel::AtLeastOnce, QoSLevel::AtLeastOnce.label());
            ui.selectable_value(qos, QoSLevel::ExactlyOnce, QoSLevel::ExactlyOnce.label());
        });
}

pub(crate) fn format_duration_us(us: u64) -> String {
    if us < 1_000_000 {
        format!("{:.0} ms", us as f64 / 1_000.0)
    } else if us < 60_000_000 {
        format!("{:.2} s", us as f64 / 1_000_000.0)
    } else {
        let mins = us / 60_000_000;
        let secs = (us % 60_000_000) as f64 / 1_000_000.0;
        format!("{mins}m {secs:05.2}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_microsecond_durations_readably() {
        assert_eq!(format_duration_us(500_000), "500 ms");
        assert_eq!(format_duration_us(2_500_000), "2.50 s");
        assert_eq!(format_duration_us(65_500_000), "1m 05.50s");
    }

    #[test]
    fn sanitizes_recording_filenames() {
        assert_eq!(
            suggest_recording_filename("rfid/leitor-1/tags"),
            "rfid_leitor-1_tags_recording.json"
        );
        assert_eq!(suggest_recording_filename("###"), "rfid_recording.json");
    }
}
