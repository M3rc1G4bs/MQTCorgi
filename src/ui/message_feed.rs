use crate::core::{MessageDirection, MqttMessage};
use crate::theme::ThemePalette;
use crate::ui::pill_badge;
use egui::RichText;
use std::collections::VecDeque;

pub const MAX_FEED_MESSAGES: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorViewMode {
    PrettyJson,
    Utf8,
    Hex,
}

/// Bounded virtualized MQTT message feed and payload inspector.
pub struct MessageFeedState {
    pub messages: VecDeque<MqttMessage>,
    pub selected_id: Option<u64>,
    pub topic_filter: String,
    pub auto_scroll: bool,
    pub view_mode: InspectorViewMode,
    filtered_indices: Vec<usize>,
    filter_dirty: bool,
}

impl Default for MessageFeedState {
    fn default() -> Self {
        Self {
            messages: VecDeque::with_capacity(MAX_FEED_MESSAGES),
            selected_id: None,
            topic_filter: String::new(),
            auto_scroll: true,
            view_mode: InspectorViewMode::PrettyJson,
            filtered_indices: Vec::new(),
            filter_dirty: false,
        }
    }
}

impl MessageFeedState {
    /// Pushes a message into the bounded ring buffer, evicting the oldest if at capacity.
    pub fn push_message(&mut self, msg: MqttMessage) {
        if self.messages.len() >= MAX_FEED_MESSAGES {
            self.messages.pop_front();
        }
        self.messages.push_back(msg);
        self.filter_dirty = true;
    }

    /// Clears all messages from the feed.
    pub fn clear(&mut self) {
        self.messages.clear();
        self.selected_id = None;
        self.filtered_indices.clear();
        self.filter_dirty = false;
    }

    fn ensure_filtered(&mut self) {
        if !self.filter_dirty {
            return;
        }
        self.filtered_indices.clear();
        let needle = self.topic_filter.trim().to_ascii_lowercase();
        if needle.is_empty() {
            self.filtered_indices.extend(0..self.messages.len());
        } else {
            for (idx, msg) in self.messages.iter().enumerate() {
                if msg.topic.to_ascii_lowercase().contains(&needle) {
                    self.filtered_indices.push(idx);
                }
            }
        }
        self.filter_dirty = false;
    }

    /// Renders the feed toolbar, virtualized message list, and selected message inspector.
    pub fn ui(&mut self, ui: &mut egui::Ui, palette: &ThemePalette) {
        self.render_toolbar(ui, palette);
        self.ensure_filtered();

        ui.add_space(4.0);
        let spacing = ui.spacing().item_spacing.x;
        let sep_w = 8.0 + spacing * 2.0;
        let total_avail = ui.available_width();
        let feed_width = ((total_avail - sep_w) * 0.54).clamp(240.0, (total_avail - sep_w - 220.0).max(240.0));
        let inspector_width = (total_avail - feed_width - sep_w).max(220.0);
        let content_height = ui.available_height().max(180.0);

        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(feed_width, content_height),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    self.render_virtual_feed(ui, palette);
                },
            );

            ui.separator();

            ui.allocate_ui_with_layout(
                egui::vec2(inspector_width, content_height),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    self.render_inspector(ui, palette);
                },
            );
        });
    }

    fn render_toolbar(&mut self, ui: &mut egui::Ui, palette: &ThemePalette) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Mensagens")
                    .strong()
                    .color(palette.text_primary),
            );

            let filter_resp = ui.add(
                egui::TextEdit::singleline(&mut self.topic_filter)
                    .hint_text("Filtrar por tópico...")
                    .desired_width(220.0),
            );
            if filter_resp.changed() {
                self.filter_dirty = true;
            }
            if !self.topic_filter.is_empty() && ui.small_button("×").clicked() {
                self.topic_filter.clear();
                self.filter_dirty = true;
            }

            ui.checkbox(&mut self.auto_scroll, "Auto-scroll");

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Limpar").clicked() {
                    self.clear();
                }
                let shown = if self.filter_dirty {
                    self.messages.len()
                } else {
                    self.filtered_indices.len()
                };
                ui.label(
                    RichText::new(format!("{shown} / {} msgs", self.messages.len()))
                        .small()
                        .color(palette.text_secondary),
                );
            });
        });
    }

    fn render_virtual_feed(&mut self, ui: &mut egui::Ui, palette: &ThemePalette) {
        let total_rows = self.filtered_indices.len();
        let row_height = 24.0;

        let frame = egui::Frame::new()
            .fill(palette.bg_panel)
            .stroke(egui::Stroke::new(1.0, palette.border_subtle))
            .corner_radius(6)
            .inner_margin(6);

        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height());
            if total_rows == 0 {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.label(
                        RichText::new("Nenhuma mensagem para exibir.")
                            .color(palette.text_muted),
                    );
                });
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt("message_feed_virtual_scroll")
                .auto_shrink([false, false])
                .stick_to_bottom(self.auto_scroll)
                .show_rows(ui, row_height, total_rows, |ui, row_range| {
                    for vis_idx in row_range {
                        let msg_idx = self.filtered_indices[vis_idx];
                        let msg = &self.messages[msg_idx];
                        let is_selected = self.selected_id == Some(msg.id);

                        let (dir_label, dir_color) = direction_style(msg.direction, palette);
                        let time_str = msg.received_at.format("%H:%M:%S%.3f").to_string();
                        let preview = payload_preview(&msg.payload, 72);

                        let row_resp = ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                if is_selected {
                                    let rect = ui.max_rect();
                                    ui.painter().rect_filled(
                                        rect,
                                        4.0,
                                        palette.corgi_accent.gamma_multiply(0.18),
                                    );
                                }

                                ui.label(
                                    RichText::new(time_str)
                                        .monospace()
                                        .small()
                                        .color(palette.text_muted),
                                );
                                pill_badge(ui, dir_label, palette.bg_base, dir_color);

                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                let label_resp = ui.selectable_label(
                                    is_selected,
                                    RichText::new(format!("{}  —  {}", msg.topic, preview))
                                        .monospace()
                                        .small()
                                        .color(palette.text_primary),
                                );
                                if label_resp.clicked() {
                                    self.selected_id = Some(msg.id);
                                }
                            },
                        );

                        if row_resp.response.clicked() {
                            self.selected_id = Some(msg.id);
                        }
                    }
                });
        });
    }

    fn render_inspector(&mut self, ui: &mut egui::Ui, palette: &ThemePalette) {
        let frame = egui::Frame::new()
            .fill(palette.bg_panel)
            .stroke(egui::Stroke::new(1.0, palette.border_subtle))
            .corner_radius(6)
            .inner_margin(8);

        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height());
            let Some(msg) = self
                .selected_id
                .and_then(|id| self.messages.iter().find(|m| m.id == id))
            else {
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.label(
                        RichText::new("Selecione uma mensagem à esquerda para inspecionar.")
                            .color(palette.text_muted),
                    );
                });
                return;
            };

            let (dir_label, dir_color) = direction_style(msg.direction, palette);
            ui.horizontal_wrapped(|ui| {
                pill_badge(ui, dir_label, palette.bg_base, dir_color);
                pill_badge(
                    ui,
                    msg.qos.label(),
                    palette.text_secondary,
                    palette.bg_elevated,
                );
                if msg.retain {
                    pill_badge(ui, "RETAIN", palette.bg_base, palette.status_warning);
                }
                ui.label(
                    RichText::new(format!(
                        "{} • {} bytes",
                        msg.received_at.format("%Y-%m-%d %H:%M:%S%.3f"),
                        msg.payload.len()
                    ))
                    .small()
                    .color(palette.text_secondary),
                );
            });

            ui.add_space(4.0);
            ui.label(
                RichText::new(&msg.topic)
                    .monospace()
                    .strong()
                    .color(palette.corgi_accent),
            );
            ui.add_space(4.0);

            let (formatted, note) = format_payload_for_inspector(&msg.payload, self.view_mode);

            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut self.view_mode,
                    InspectorViewMode::PrettyJson,
                    "JSON",
                );
                ui.selectable_value(&mut self.view_mode, InspectorViewMode::Utf8, "UTF-8");
                ui.selectable_value(&mut self.view_mode, InspectorViewMode::Hex, "Hex");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Copiar Payload").clicked() {
                        ui.ctx().copy_text(formatted.clone());
                    }
                });
            });

            if let Some(note_text) = note {
                ui.label(
                    RichText::new(note_text)
                        .small()
                        .color(palette.status_warning),
                );
            }

            ui.separator();
            egui::ScrollArea::both()
                .id_salt("inspector_payload_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut read_only = formatted.as_str();
                    ui.add_sized(
                        ui.available_size(),
                        egui::TextEdit::multiline(&mut read_only)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    );
                });
        });
    }
}

fn direction_style(
    direction: MessageDirection,
    palette: &ThemePalette,
) -> (&'static str, egui::Color32) {
    match direction {
        MessageDirection::Incoming => ("IN", palette.badge_incoming),
        MessageDirection::ManualOut => ("PUB", palette.badge_manual_out),
        MessageDirection::ReplayOut => ("REPLAY", palette.badge_replay_out),
    }
}

fn payload_preview(bytes: &[u8], max_chars: usize) -> String {
    if bytes.is_empty() {
        return "<vazio>".to_string();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            let single_line: String = text
                .chars()
                .map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c })
                .take(max_chars + 1)
                .collect();
            if single_line.chars().count() > max_chars {
                let truncated: String = single_line.chars().take(max_chars).collect();
                format!("{truncated}…")
            } else {
                single_line
            }
        }
        Err(_) => format!("<{} bytes binários>", bytes.len()),
    }
}

/// Formats raw payload bytes for display in the inspector pane.
pub fn format_payload_for_inspector(
    bytes: &[u8],
    mode: InspectorViewMode,
) -> (String, Option<&'static str>) {
    match mode {
        InspectorViewMode::PrettyJson => {
            if let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) {
                if let Ok(pretty) = serde_json::to_string_pretty(&value) {
                    return (pretty, None);
                }
            }
            match std::str::from_utf8(bytes) {
                Ok(text) => (
                    text.to_string(),
                    Some("Payload não é JSON válido; exibindo como UTF-8."),
                ),
                Err(_) => (
                    format_hex_dump(bytes),
                    Some("Payload binário (não-UTF-8); exibindo em Hex."),
                ),
            }
        }
        InspectorViewMode::Utf8 => match std::str::from_utf8(bytes) {
            Ok(text) => (text.to_string(), None),
            Err(_) => (
                String::from_utf8_lossy(bytes).into_owned(),
                Some("Contém bytes inválidos em UTF-8 (substituídos por )."),
            ),
        },
        InspectorViewMode::Hex => (format_hex_dump(bytes), None),
    }
}

fn format_hex_dump(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (line_idx, chunk) in bytes.chunks(16).enumerate() {
        if line_idx > 0 {
            out.push('\n');
        }
        out.push_str(&format!("{:08X}  ", line_idx * 16));
        for i in 0..16 {
            if let Some(b) = chunk.get(i) {
                out.push_str(&format!("{b:02X} "));
            } else {
                out.push_str("   ");
            }
            if i == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        for &b in chunk {
            let ch = if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            };
            out.push(ch);
        }
        out.push('|');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::QoSLevel;
    use chrono::Local;

    fn make_msg(id: u64, topic: &str, payload: &[u8]) -> MqttMessage {
        MqttMessage {
            id,
            received_at: Local::now(),
            topic: topic.to_string(),
            payload: payload.to_vec(),
            qos: QoSLevel::AtMostOnce,
            retain: false,
            direction: MessageDirection::Incoming,
        }
    }

    #[test]
    fn ring_buffer_bounds_at_max_messages() {
        let mut feed = MessageFeedState::default();
        for i in 0..(MAX_FEED_MESSAGES as u64 + 25) {
            feed.push_message(make_msg(i, "rfid/test", b"ok"));
        }
        assert_eq!(feed.messages.len(), MAX_FEED_MESSAGES);
        assert_eq!(feed.messages.front().unwrap().id, 25);
        assert_eq!(feed.messages.back().unwrap().id, MAX_FEED_MESSAGES as u64 + 24);
    }

    #[test]
    fn inspector_formats_json_utf8_and_hex() {
        let (pretty, note) =
            format_payload_for_inspector(br#"{"tag":"E200","rssi":-42}"#, InspectorViewMode::PrettyJson);
        assert!(note.is_none());
        assert!(pretty.contains('\n'));
        assert!(pretty.contains("\"tag\": \"E200\""));

        let (hex, hex_note) = format_payload_for_inspector(&[0xFF, 0x00, 0x41], InspectorViewMode::Hex);
        assert!(hex_note.is_none());
        assert!(hex.contains("FF 00 41"));
        assert!(hex.contains("|..A|"));
    }
}
