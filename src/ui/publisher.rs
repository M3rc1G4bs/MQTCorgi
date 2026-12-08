use crate::core::{CoreCommand, QoSLevel};
use crate::theme::ThemePalette;
use crate::ui::qos_selector;
use egui::RichText;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishPayloadMode {
    Utf8,
    Hex,
}

/// Manual MQTT message composer panel.
pub struct PublisherState {
    pub topic: String,
    pub payload: String,
    pub mode: PublishPayloadMode,
    pub qos: QoSLevel,
    pub retain: bool,
    pub error: Option<String>,
}

impl Default for PublisherState {
    fn default() -> Self {
        Self {
            topic: String::new(),
            payload: String::new(),
            mode: PublishPayloadMode::Utf8,
            qos: QoSLevel::AtLeastOnce,
            retain: false,
            error: None,
        }
    }
}

impl PublisherState {
    /// Renders the manual publisher composer and returns a `Publish` command when submitted.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        is_connected: bool,
    ) -> Option<CoreCommand> {
        let mut command = None;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Publicar Mensagem")
                    .strong()
                    .color(palette.text_primary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .selectable_label(self.mode == PublishPayloadMode::Hex, "Hex")
                    .clicked()
                {
                    self.mode = PublishPayloadMode::Hex;
                    self.error = None;
                }
                if ui
                    .selectable_label(self.mode == PublishPayloadMode::Utf8, "UTF-8")
                    .clicked()
                {
                    self.mode = PublishPayloadMode::Utf8;
                    self.error = None;
                }
            });
        });
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            ui.add_enabled(
                is_connected,
                egui::TextEdit::singleline(&mut self.topic)
                    .hint_text("Tópico de destino (ex: rfid/comando)")
                    .desired_width((ui.available_width() - 235.0).max(80.0)),
            );
            qos_selector(ui, "pub_qos", &mut self.qos);
            ui.checkbox(&mut self.retain, "Retain");

            let can_publish = is_connected && !self.topic.trim().is_empty();
            let pub_btn = ui.add_enabled(
                can_publish,
                egui::Button::new(
                    RichText::new("Publicar")
                        .color(if can_publish {
                            palette.bg_base
                        } else {
                            palette.text_muted
                        })
                        .strong(),
                )
                .fill(if can_publish {
                    palette.badge_manual_out
                } else {
                    palette.bg_elevated
                }),
            );
            if pub_btn.clicked() {
                match self.build_payload_bytes() {
                    Ok(bytes) => {
                        self.error = None;
                        command = Some(CoreCommand::Publish {
                            topic: self.topic.trim().to_string(),
                            payload: bytes,
                            qos: self.qos,
                            retain: self.retain,
                        });
                    }
                    Err(err) => {
                        self.error = Some(err);
                    }
                }
            } else if !is_connected {
                pub_btn.on_disabled_hover_text("Conecte-se ao broker para publicar");
            } else if self.topic.trim().is_empty() {
                pub_btn.on_disabled_hover_text("Informe o tópico de publicação");
            }
        });

        ui.add_space(4.0);
        let hint = match self.mode {
            PublishPayloadMode::Utf8 => "Payload UTF-8 / JSON...",
            PublishPayloadMode::Hex => "Bytes em hex (ex: 01 A4 FF 00)...",
        };
        let err_reserve = if self.error.is_some() { 20.0 } else { 0.0 };
        let payload_h = (ui.available_height() - err_reserve).max(72.0);
        egui::ScrollArea::vertical()
            .id_salt("publisher_payload_scroll")
            .max_height(payload_h)
            .show(ui, |ui| {
                ui.add_sized(
                    [ui.available_width(), (payload_h - 4.0).max(68.0)],
                    egui::TextEdit::multiline(&mut self.payload)
                        .font(egui::TextStyle::Monospace)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY),
                );
            });

        if let Some(err) = &self.error {
            ui.label(RichText::new(err).small().color(palette.status_error));
        }

        command
    }

    fn build_payload_bytes(&self) -> Result<Vec<u8>, String> {
        match self.mode {
            PublishPayloadMode::Utf8 => Ok(self.payload.as_bytes().to_vec()),
            PublishPayloadMode::Hex => parse_hex_bytes(&self.payload),
        }
    }
}

/// Parses whitespace- or colon-separated hexadecimal bytes into raw bytes.
pub fn parse_hex_bytes(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':' && *c != '-')
        .collect();
    if !cleaned.len().is_multiple_of(2) {
        return Err("Entrada hex deve conter quantidade par de dígitos.".to_string());
    }

    let mut out = Vec::with_capacity(cleaned.len() / 2);
    for chunk in cleaned.as_bytes().chunks_exact(2) {
        let hex_pair = std::str::from_utf8(chunk)
            .map_err(|_| "Caractere inválido na entrada hex.".to_string())?;
        let byte = u8::from_str_radix(hex_pair, 16)
            .map_err(|_| format!("Byte hex inválido: '{hex_pair}'"))?;
        out.push(byte);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_with_spaces_and_colons() {
        assert_eq!(
            parse_hex_bytes("0A ff:10-2b").unwrap(),
            vec![0x0A, 0xFF, 0x10, 0x2B]
        );
        assert!(parse_hex_bytes("0AF").is_err());
        assert!(parse_hex_bytes("ZZ").is_err());
    }
}
