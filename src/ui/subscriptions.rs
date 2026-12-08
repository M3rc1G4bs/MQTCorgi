use crate::core::{CoreCommand, QoSLevel};
use crate::theme::ThemePalette;
use crate::ui::{format_duration_us, pill_badge, qos_selector};
use egui::RichText;

/// Active MQTT topic subscription tracked by the UI.
#[derive(Debug, Clone)]
pub struct ActiveSubscription {
    pub topic: String,
    pub qos: QoSLevel,
}

/// Manages topic subscriptions and one-click per-topic recording controls.
pub struct SubscriptionsState {
    pub topic_input: String,
    pub qos_input: QoSLevel,
    pub active_topics: Vec<ActiveSubscription>,
    pub recording_topic: Option<String>,
    pub recording_count: usize,
    pub recording_elapsed_us: u64,
}

impl Default for SubscriptionsState {
    fn default() -> Self {
        Self {
            topic_input: String::new(),
            qos_input: QoSLevel::AtLeastOnce,
            active_topics: Vec::new(),
            recording_topic: None,
            recording_count: 0,
            recording_elapsed_us: 0,
        }
    }
}

impl SubscriptionsState {
    pub fn on_subscribed(&mut self, topic: String, qos: QoSLevel) {
        if let Some(existing) = self.active_topics.iter_mut().find(|s| s.topic == topic) {
            existing.qos = qos;
        } else {
            self.active_topics.push(ActiveSubscription { topic, qos });
        }
    }

    pub fn on_unsubscribed(&mut self, topic: &str) {
        self.active_topics.retain(|s| s.topic != topic);
    }

    pub fn on_recording_started(&mut self, topic: String) {
        self.recording_topic = Some(topic);
        self.recording_count = 0;
        self.recording_elapsed_us = 0;
    }

    pub fn on_recording_tick(&mut self, topic: &str, count: usize, elapsed_us: u64) {
        if self.recording_topic.as_deref() == Some(topic) {
            self.recording_count = count;
            self.recording_elapsed_us = elapsed_us;
        }
    }

    pub fn on_recording_finished(&mut self) {
        self.recording_topic = None;
        self.recording_count = 0;
        self.recording_elapsed_us = 0;
    }

    pub fn is_recording(&self) -> bool {
        self.recording_topic.is_some()
    }

    /// Renders the subscriptions panel and returns commands for the MQTT actor.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        is_connected: bool,
        is_replaying: bool,
    ) -> Vec<CoreCommand> {
        let mut commands = Vec::new();

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Inscrições & Gravação")
                    .strong()
                    .color(palette.text_primary),
            );
            if let Some(topic) = &self.recording_topic {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_badge(
                        ui,
                        &format!(
                            "REC: {} ({} • {})",
                            topic,
                            self.recording_count,
                            format_duration_us(self.recording_elapsed_us)
                        ),
                        palette.bg_base,
                        palette.status_error,
                    );
                });
            }
        });
        ui.add_space(4.0);

        let mut submit_subscribe = false;
        ui.horizontal(|ui| {
            let input_resp = ui.add_enabled(
                is_connected,
                egui::TextEdit::singleline(&mut self.topic_input)
                    .hint_text("Tópico (ex: rfid/leitor1/#)")
                    .desired_width((ui.available_width() - 165.0).max(100.0)),
            );
            if input_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit_subscribe = true;
            }

            qos_selector(ui, "sub_qos", &mut self.qos_input);

            let can_subscribe = is_connected && !self.topic_input.trim().is_empty();
            let sub_btn = ui.add_enabled(
                can_subscribe,
                egui::Button::new(RichText::new("Assinar").color(palette.bg_base).strong())
                    .fill(palette.corgi_accent),
            );
            if sub_btn.clicked() {
                submit_subscribe = true;
            } else if !is_connected {
                sub_btn.on_disabled_hover_text("Conecte-se a um broker para assinar tópicos");
            }
        });

        if submit_subscribe && is_connected {
            let topic = self.topic_input.trim().to_string();
            if !topic.is_empty() {
                commands.push(CoreCommand::Subscribe {
                    topic,
                    qos: self.qos_input,
                });
                self.topic_input.clear();
            }
        }

        ui.add_space(6.0);
        let list_h = ui.available_height().max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("subscriptions_list")
            .max_height(list_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.active_topics.is_empty() {
                    ui.label(
                        RichText::new("Nenhum tópico assinado nesta sessão.")
                            .small()
                            .color(palette.text_muted),
                    );
                    return;
                }

                for sub in &self.active_topics {
                    self.render_subscription_row(
                        ui,
                        palette,
                        sub,
                        is_connected,
                        is_replaying,
                        &mut commands,
                    );
                }
            });

        commands
    }

    fn render_subscription_row(
        &self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        sub: &ActiveSubscription,
        is_connected: bool,
        is_replaying: bool,
        commands: &mut Vec<CoreCommand>,
    ) {
        let is_this_recording = self.recording_topic.as_deref() == Some(sub.topic.as_str());
        let frame = egui::Frame::new()
            .fill(if is_this_recording {
                palette.status_error.gamma_multiply(0.14)
            } else {
                palette.bg_input
            })
            .stroke(egui::Stroke::new(
                1.0,
                if is_this_recording {
                    palette.status_error
                } else {
                    palette.border_subtle
                },
            ))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(8, 4));

        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&sub.topic)
                        .monospace()
                        .color(palette.text_primary),
                )
                .on_hover_text(&sub.topic);

                pill_badge(
                    ui,
                    sub.qos.label(),
                    palette.text_secondary,
                    palette.bg_elevated,
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let unsub_btn = ui.add_enabled(
                        is_connected && !is_this_recording,
                        egui::Button::new("×").small(),
                    );
                    if unsub_btn.clicked() {
                        commands.push(CoreCommand::Unsubscribe {
                            topic: sub.topic.clone(),
                        });
                    } else if is_this_recording {
                        unsub_btn.on_disabled_hover_text(
                            "Pare a gravação antes de cancelar a inscrição",
                        );
                    }

                    if is_this_recording {
                        let stop_btn = ui.add(
                            egui::Button::new(
                                RichText::new("Parar").small().color(palette.bg_base).strong(),
                            )
                            .fill(palette.status_error),
                        );
                        if stop_btn.clicked() {
                            commands.push(CoreCommand::StopRecording);
                        }
                    } else {
                        let can_record =
                            is_connected && !is_replaying && self.recording_topic.is_none();
                        let rec_btn = ui.add_enabled(
                            can_record,
                            egui::Button::new(
                                RichText::new("Gravar")
                                    .small()
                                    .color(if can_record {
                                        palette.bg_base
                                    } else {
                                        palette.text_muted
                                    })
                                    .strong(),
                            )
                            .fill(if can_record {
                                palette.corgi_blush
                            } else {
                                palette.bg_elevated
                            }),
                        );
                        if rec_btn.clicked() {
                            commands.push(CoreCommand::StartRecording {
                                topic: sub.topic.clone(),
                            });
                        } else if is_replaying {
                            rec_btn.on_disabled_hover_text(
                                "Pare o replay ativo antes de iniciar uma gravação",
                            );
                        } else if self.recording_topic.is_some() {
                            rec_btn.on_disabled_hover_text(
                                "Já existe uma gravação em andamento",
                            );
                        } else if !is_connected {
                            rec_btn.on_disabled_hover_text("Conecte-se ao broker para gravar");
                        }
                    }
                });
            });
        });
        ui.add_space(3.0);
    }
}
