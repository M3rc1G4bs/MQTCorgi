use crate::core::recording::{load_from_path, RecordingFile};
use crate::core::{CoreCommand, RecordingSummary, ReplayProgress};
use crate::theme::ThemePalette;
use crate::ui::{format_duration_us, pill_badge};
use egui::RichText;
use std::path::PathBuf;

/// Replay toolbar controlling JSON recording loading, target topic override, and playback progress.
#[derive(Default)]
pub struct ReplayBarState {
    pub loaded_recording: Option<RecordingFile>,
    pub summary: Option<RecordingSummary>,
    pub target_topic: String,
    pub is_replaying: bool,
    pub progress: Option<ReplayProgress>,
    pub last_status_note: Option<String>,
    pub load_error: Option<String>,
}

impl ReplayBarState {
    pub fn on_replay_started(&mut self, total: usize, total_duration_us: u64, _target_topic: String) {
        self.is_replaying = true;
        self.last_status_note = None;
        self.progress = Some(ReplayProgress {
            sent: 0,
            total,
            elapsed_us: 0,
            total_duration_us,
            max_drift_ms: 0,
            drift_warning: false,
        });
    }

    pub fn on_replay_progress(&mut self, progress: ReplayProgress) {
        self.progress = Some(progress);
    }

    pub fn on_replay_finished(&mut self, sent: usize, aborted_reason: Option<String>) {
        self.is_replaying = false;
        if let Some(prog) = &mut self.progress {
            prog.sent = sent;
        }
        self.last_status_note = Some(match aborted_reason {
            Some(reason) => format!("Replay interrompido ({sent} enviadas): {reason}"),
            None => format!("Replay concluído ({sent} mensagens enviadas)."),
        });
    }

    /// Loads a recording file from disk into the replay bar.
    pub fn load_file(&mut self, path: PathBuf) {
        match load_from_path(&path) {
            Ok(file) => {
                let summary = file.summary(Some(path));
                self.target_topic = file.source_topic.clone();
                self.loaded_recording = Some(file);
                self.summary = Some(summary);
                self.progress = None;
                self.last_status_note = None;
                self.load_error = None;
            }
            Err(err) => {
                self.load_error = Some(format!("Erro ao carregar gravação: {err}"));
            }
        }
    }

    /// Renders the replay bar and returns an optional `StartReplay` / `StopReplay` command.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        is_connected: bool,
        is_recording: bool,
    ) -> Option<CoreCommand> {
        let mut command = None;

        let frame = egui::Frame::new()
            .fill(palette.bg_panel)
            .stroke(egui::Stroke::new(
                1.0,
                if self.is_replaying {
                    palette.badge_replay_out
                } else {
                    palette.border_subtle
                },
            ))
            .corner_radius(6)
            .inner_margin(egui::Margin::symmetric(10, 8));

        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Replay")
                        .strong()
                        .color(palette.badge_replay_out),
                );

                let load_btn = ui.add_enabled(
                    !self.is_replaying,
                    egui::Button::new("Carregar JSON"),
                );
                if load_btn.clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("JSON", &["json"])
                        .pick_file()
                    {
                        self.load_file(path);
                    }
                } else if self.is_replaying {
                    load_btn.on_disabled_hover_text("Pare o replay antes de carregar outro arquivo");
                }

                if let Some(summary) = &self.summary {
                    let file_label = summary
                        .file_path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("gravação.json");
                    ui.label(
                        RichText::new(file_label)
                            .strong()
                            .color(palette.text_primary),
                    );
                    pill_badge(
                        ui,
                        &format!(
                            "{} msgs • {}",
                            summary.message_count,
                            format_duration_us(summary.total_duration_us)
                        ),
                        palette.text_primary,
                        palette.bg_elevated,
                    );
                    ui.label(
                        RichText::new(format!("Origem: {}", summary.source_topic))
                            .small()
                            .color(palette.text_secondary),
                    );

                    ui.separator();
                    ui.label(
                        RichText::new("Tópico destino:")
                            .small()
                            .color(palette.text_secondary),
                    );
                    ui.add_enabled(
                        !self.is_replaying,
                        egui::TextEdit::singleline(&mut self.target_topic)
                            .hint_text("Tópico de destino")
                            .desired_width(210.0),
                    );
                } else {
                    ui.label(
                        RichText::new("Carregue um arquivo .json gravado para reproduzir.")
                            .small()
                            .color(palette.text_muted),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.is_replaying {
                        let stop_btn = ui.add(
                            egui::Button::new(
                                RichText::new("Parar")
                                    .color(palette.bg_base)
                                    .strong(),
                            )
                            .fill(palette.status_error),
                        );
                        if stop_btn.clicked() {
                            command = Some(CoreCommand::StopReplay);
                        }
                    } else {
                        let has_messages = self
                            .loaded_recording
                            .as_ref()
                            .is_some_and(|r| !r.messages.is_empty());
                        let has_target = !self.target_topic.trim().is_empty();
                        let can_play =
                            is_connected && !is_recording && has_messages && has_target;

                        let play_btn = ui.add_enabled(
                            can_play,
                            egui::Button::new(
                                RichText::new("Reproduzir")
                                    .color(if can_play {
                                        palette.bg_base
                                    } else {
                                        palette.text_muted
                                    })
                                    .strong(),
                            )
                            .fill(if can_play {
                                palette.badge_replay_out
                            } else {
                                palette.bg_elevated
                            }),
                        );

                        if play_btn.clicked() {
                            if let Some(recording) = self.loaded_recording.clone() {
                                let trimmed = self.target_topic.trim().to_string();
                                let override_topic = if trimmed == recording.source_topic {
                                    None
                                } else {
                                    Some(trimmed)
                                };
                                command = Some(CoreCommand::StartReplay {
                                    recording,
                                    target_topic_override: override_topic,
                                });
                            }
                        } else if !is_connected {
                            play_btn.on_disabled_hover_text(
                                "Conecte-se a um broker para reproduzir",
                            );
                        } else if is_recording {
                            play_btn.on_disabled_hover_text(
                                "Pare a gravação ativa antes de iniciar um replay",
                            );
                        } else if self.loaded_recording.is_none() {
                            play_btn.on_disabled_hover_text(
                                "Carregue uma gravação JSON primeiro",
                            );
                        } else if !has_messages {
                            play_btn.on_disabled_hover_text(
                                "A gravação selecionada não possui mensagens",
                            );
                        } else if !has_target {
                            play_btn.on_disabled_hover_text(
                                "Informe o tópico de destino",
                            );
                        }
                    }
                });
            });

            if let Some(prog) = &self.progress {
                ui.add_space(6.0);
                let fraction = if prog.total == 0 {
                    0.0
                } else {
                    (prog.sent as f32 / prog.total as f32).clamp(0.0, 1.0)
                };
                ui.horizontal(|ui| {
                    let bar_width = (ui.available_width() - if prog.drift_warning { 150.0 } else { 0.0 }).max(120.0);
                    ui.add_sized(
                        [bar_width, 18.0],
                        egui::ProgressBar::new(fraction)
                            .fill(palette.badge_replay_out)
                            .text(format!(
                                "msg {} / {}  •  {} / {}",
                                prog.sent,
                                prog.total,
                                format_duration_us(prog.elapsed_us),
                                format_duration_us(prog.total_duration_us)
                            )),
                    );
                    if prog.drift_warning {
                        pill_badge(
                            ui,
                            &format!("[!] Drift {} ms", prog.max_drift_ms),
                            palette.bg_base,
                            palette.status_warning,
                        );
                    }
                });
            }

            if let Some(note) = &self.last_status_note {
                ui.add_space(4.0);
                ui.label(
                    RichText::new(note)
                        .small()
                        .color(palette.text_secondary),
                );
            }
            if let Some(err) = &self.load_error {
                ui.add_space(4.0);
                ui.label(RichText::new(err).small().color(palette.status_error));
            }
        });

        command
    }
}
