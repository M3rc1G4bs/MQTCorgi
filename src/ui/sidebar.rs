use crate::core::profiles::{
    delete_password, load_password, load_profiles, save_password, save_profiles,
};
use crate::core::{ConnectionProfile, ConnectionStatus};
use crate::theme::ThemePalette;
use egui::{RichText, Stroke};

/// Actions emitted by the connection profiles sidebar to the top-level app.
#[derive(Debug, Clone)]
pub enum SidebarAction {
    Connect {
        profile: ConnectionProfile,
        password: Option<String>,
    },
    Disconnect,
    Error(String),
    Info(String),
}

struct ProfileEditor {
    is_new: bool,
    profile: ConnectionProfile,
    port_text: String,
    keep_alive_text: String,
    username_text: String,
    password_text: String,
    validation_error: Option<String>,
}

/// Manages saved MQTT connection profiles and the profile editor modal.
pub struct SidebarState {
    pub profiles: Vec<ConnectionProfile>,
    pub selected_profile_id: Option<String>,
    pub active_profile_id: Option<String>,
    session_password: String,
    editor: Option<ProfileEditor>,
    confirm_delete_id: Option<String>,
    startup_error: Option<String>,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self::new()
    }
}

impl SidebarState {
    /// Loads persisted profiles from disk or falls back to a default profile on error.
    pub fn new() -> Self {
        let (profiles, startup_error) = match load_profiles() {
            Ok(list) if !list.is_empty() => (list, None),
            Ok(_) => (vec![ConnectionProfile::default()], None),
            Err(err) => (
                vec![ConnectionProfile::default()],
                Some(format!("Falha ao carregar perfis salvos: {err}")),
            ),
        };
        let selected_profile_id = profiles.first().map(|p| p.id.clone());
        Self {
            profiles,
            selected_profile_id,
            active_profile_id: None,
            session_password: String::new(),
            editor: None,
            confirm_delete_id: None,
            startup_error,
        }
    }

    /// Takes any startup profile-loading error once so the app can display it.
    pub fn take_startup_error(&mut self) -> Option<String> {
        self.startup_error.take()
    }

    /// Returns the name of the active (or selected) profile for top-bar display.
    pub fn active_profile_name(&self) -> Option<&str> {
        let id = self
            .active_profile_id
            .as_deref()
            .or(self.selected_profile_id.as_deref())?;
        self.profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.as_str())
    }

    /// Renders the left sidebar with saved profiles and connection controls.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        status: &ConnectionStatus,
    ) -> Vec<SidebarAction> {
        let mut actions = Vec::new();
        let is_busy_or_connected = !matches!(
            status,
            ConnectionStatus::Disconnected | ConnectionStatus::Error(_)
        );

        ui.horizontal(|ui| {
            ui.heading(RichText::new("Perfis").color(palette.text_primary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("+ Novo").clicked() {
                    self.open_new_editor();
                }
            });
        });
        ui.add_space(4.0);
        ui.separator();

        let footer_height = 148.0;
        let list_height = (ui.available_height() - footer_height).max(120.0);

        egui::ScrollArea::vertical()
            .id_salt("profiles_scroll")
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_profile_list(ui, palette, is_busy_or_connected, &mut actions);
            });

        ui.separator();
        self.render_selected_footer(ui, palette, status, is_busy_or_connected, &mut actions);
        actions
    }

    /// Renders the profile creation/editing modal if currently open.
    pub fn modal_ui(&mut self, ctx: &egui::Context, palette: &ThemePalette) -> Vec<SidebarAction> {
        let mut actions = Vec::new();
        if self.editor.is_none() {
            return actions;
        }

        let mut close_modal = false;
        let mut save_requested = false;

        let title = if self.editor.as_ref().is_some_and(|e| e.is_new) {
            "Novo Perfil MQTT"
        } else {
            "Editar Perfil MQTT"
        };

        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .default_width(400.0)
            .max_width(420.0)
            .show(ctx, |ui| {
                if let Some(editor) = &mut self.editor {
                    render_editor_fields(ui, editor, palette);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Cancelar").clicked() {
                            close_modal = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let save_btn = egui::Button::new(
                                RichText::new("Salvar Perfil")
                                    .color(palette.bg_base)
                                    .strong(),
                            )
                            .fill(palette.corgi_accent);
                            if ui.add(save_btn).clicked() {
                                save_requested = true;
                            }
                        });
                    });
                }
            });

        if save_requested {
            match self.commit_editor() {
                Ok(saved_info) => {
                    actions.push(SidebarAction::Info(saved_info));
                    close_modal = true;
                }
                Err(err_msg) => {
                    if let Some(editor) = &mut self.editor {
                        editor.validation_error = Some(err_msg);
                    }
                }
            }
        }

        if close_modal {
            self.editor = None;
        }

        actions
    }

    fn render_profile_list(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        is_busy_or_connected: bool,
        actions: &mut Vec<SidebarAction>,
    ) {
        let mut edit_target: Option<ConnectionProfile> = None;
        let mut delete_confirmed_id: Option<String> = None;

        for profile in &self.profiles {
            let is_selected = self.selected_profile_id.as_deref() == Some(&profile.id);
            let is_active = self.active_profile_id.as_deref() == Some(&profile.id)
                && is_busy_or_connected;

            let fill = if is_selected {
                palette.bg_elevated
            } else {
                palette.bg_panel
            };
            let stroke = if is_active {
                Stroke::new(1.5, palette.status_connected)
            } else if is_selected {
                Stroke::new(1.0, palette.border_focus)
            } else {
                Stroke::new(1.0, palette.border_subtle)
            };

            let frame = egui::Frame::new()
                .fill(fill)
                .stroke(stroke)
                .corner_radius(6)
                .inner_margin(8);

            frame.show(ui, |ui| {
                ui.set_width(ui.available_width());
                let header_resp = ui
                    .horizontal(|ui| {
                        let dot_color = if is_active {
                            palette.status_connected
                        } else {
                            palette.text_muted
                        };
                        crate::ui::paint_dot(ui, 4.5, dot_color);
                        let name_label = ui.add(
                            egui::Label::new(
                                RichText::new(&profile.name)
                                    .strong()
                                    .color(if is_selected {
                                        palette.corgi_accent
                                    } else {
                                        palette.text_primary
                                    }),
                            )
                            .sense(egui::Sense::click()),
                        );
                        if name_label.clicked() {
                            self.selected_profile_id = Some(profile.id.clone());
                            self.confirm_delete_id = None;
                        }
                    })
                    .response;

                if header_resp.clicked() {
                    self.selected_profile_id = Some(profile.id.clone());
                }

                ui.label(
                    RichText::new(format!("{}:{}", profile.host, profile.port))
                        .small()
                        .color(palette.text_secondary),
                );

                ui.horizontal(|ui| {
                    if ui.small_button("Editar").clicked() {
                        edit_target = Some(profile.clone());
                    }

                    if self.confirm_delete_id.as_deref() == Some(&profile.id) {
                        let confirm_btn = egui::Button::new(
                            RichText::new("Confirmar").small().color(palette.bg_base),
                        )
                        .fill(palette.status_error);
                        if ui.add(confirm_btn).clicked() {
                            delete_confirmed_id = Some(profile.id.clone());
                        }
                        if ui.small_button("Cancelar").clicked() {
                            self.confirm_delete_id = None;
                        }
                    } else {
                        let can_delete = !is_active && self.profiles.len() > 1;
                        let del_btn = ui.add_enabled(can_delete, egui::Button::new("Excluir").small());
                        if del_btn.clicked() {
                            self.confirm_delete_id = Some(profile.id.clone());
                        } else if is_active {
                            del_btn.on_disabled_hover_text("Desconecte antes de excluir o perfil ativo");
                        } else if self.profiles.len() <= 1 {
                            del_btn.on_disabled_hover_text("Mantenha ao menos um perfil salvo");
                        }
                    }
                });
            });
            ui.add_space(4.0);
        }

        if let Some(profile) = edit_target {
            self.open_edit_editor(profile, actions);
        }
        if let Some(id) = delete_confirmed_id {
            self.delete_profile(&id, actions);
        }
    }

    fn render_selected_footer(
        &mut self,
        ui: &mut egui::Ui,
        palette: &ThemePalette,
        status: &ConnectionStatus,
        is_busy_or_connected: bool,
        actions: &mut Vec<SidebarAction>,
    ) {
        let Some(selected) = self
            .selected_profile_id
            .as_ref()
            .and_then(|id| self.profiles.iter().find(|p| &p.id == id))
            .cloned()
        else {
            ui.label(RichText::new("Selecione um perfil").color(palette.text_muted));
            return;
        };

        ui.label(
            RichText::new(&selected.name)
                .strong()
                .color(palette.corgi_accent),
        );
        ui.label(
            RichText::new(format!("{}:{}", selected.host, selected.port))
                .small()
                .color(palette.text_secondary),
        );
        ui.label(
            RichText::new(format!("Client ID: {}", selected.client_id))
                .small()
                .color(palette.text_muted),
        );

        if let Some(user) = &selected.username {
            ui.label(
                RichText::new(format!("Usuário: {user}"))
                    .small()
                    .color(palette.text_secondary),
            );
            if !selected.save_password && !is_busy_or_connected {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Senha:").small().color(palette.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut self.session_password)
                            .password(true)
                            .hint_text("Senha temporária")
                            .desired_width(f32::INFINITY),
                    );
                });
            }
        }

        ui.add_space(6.0);
        if is_busy_or_connected {
            let label = match status {
                ConnectionStatus::Connected => "Desconectar",
                ConnectionStatus::Connecting => "Cancelar Conexão",
                ConnectionStatus::Reconnecting { .. } => "Interromper Reconexão",
                _ => "Desconectar",
            };
            let btn = egui::Button::new(RichText::new(label).color(palette.bg_base).strong())
                .fill(palette.status_error)
                .min_size(egui::vec2(ui.available_width(), 30.0));
            if ui.add(btn).clicked() {
                actions.push(SidebarAction::Disconnect);
            }
        } else {
            let btn = egui::Button::new(RichText::new("Conectar").color(palette.bg_base).strong())
                .fill(palette.corgi_accent)
                .min_size(egui::vec2(ui.available_width(), 30.0));
            if ui.add(btn).clicked() {
                let password = self.resolve_password(&selected, actions);
                self.active_profile_id = Some(selected.id.clone());
                actions.push(SidebarAction::Connect {
                    profile: selected,
                    password,
                });
            }
        }
    }

    fn resolve_password(
        &self,
        profile: &ConnectionProfile,
        actions: &mut Vec<SidebarAction>,
    ) -> Option<String> {
        profile.username.as_ref()?;
        if profile.save_password {
            match load_password(&profile.id) {
                Ok(pw) => pw,
                Err(err) => {
                    actions.push(SidebarAction::Error(format!(
                        "Não foi possível ler a senha no Credential Manager: {err}"
                    )));
                    None
                }
            }
        } else if self.session_password.is_empty() {
            None
        } else {
            Some(self.session_password.clone())
        }
    }

    fn open_new_editor(&mut self) {
        let profile = ConnectionProfile {
            name: format!("Broker {}", self.profiles.len() + 1),
            ..Default::default()
        };
        self.editor = Some(ProfileEditor {
            is_new: true,
            port_text: profile.port.to_string(),
            keep_alive_text: profile.keep_alive_secs.to_string(),
            username_text: String::new(),
            password_text: String::new(),
            profile,
            validation_error: None,
        });
    }

    fn open_edit_editor(
        &mut self,
        profile: ConnectionProfile,
        actions: &mut Vec<SidebarAction>,
    ) {
        let existing_pw = if profile.save_password {
            match load_password(&profile.id) {
                Ok(pw) => pw.unwrap_or_default(),
                Err(err) => {
                    actions.push(SidebarAction::Error(format!(
                        "Falha ao ler senha salva: {err}"
                    )));
                    String::new()
                }
            }
        } else {
            String::new()
        };

        self.editor = Some(ProfileEditor {
            is_new: false,
            port_text: profile.port.to_string(),
            keep_alive_text: profile.keep_alive_secs.to_string(),
            username_text: profile.username.clone().unwrap_or_default(),
            password_text: existing_pw,
            profile,
            validation_error: None,
        });
    }

    fn commit_editor(&mut self) -> Result<String, String> {
        let editor = self.editor.as_mut().ok_or("Editor indisponível")?;
        let name = editor.profile.name.trim().to_string();
        if name.is_empty() {
            return Err("Informe um nome para o perfil.".to_string());
        }
        let host = editor.profile.host.trim().to_string();
        if host.is_empty() {
            return Err("Informe o host ou IP do broker.".to_string());
        }
        let port: u16 = editor
            .port_text
            .trim()
            .parse()
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| "Porta inválida (use 1 a 65535).".to_string())?;
        let client_id = editor.profile.client_id.trim().to_string();
        if client_id.is_empty() {
            return Err("Informe um Client ID válido.".to_string());
        }
        let keep_alive_secs: u16 = editor
            .keep_alive_text
            .trim()
            .parse()
            .map_err(|_| "Keep Alive inválido (use 0 a 65535).".to_string())?;

        let username = {
            let trimmed = editor.username_text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        };

        let mut updated = editor.profile.clone();
        updated.name = name;
        updated.host = host;
        updated.port = port;
        updated.client_id = client_id;
        updated.keep_alive_secs = keep_alive_secs;
        updated.username = username;

        if updated.save_password && updated.username.is_some() {
            if !editor.password_text.is_empty() {
                save_password(&updated.id, &editor.password_text)
                    .map_err(|e| format!("Erro ao salvar senha no keyring: {e}"))?;
            }
        } else {
            let _ = delete_password(&updated.id);
            if !editor.password_text.is_empty() {
                self.session_password = editor.password_text.clone();
            }
        }

        let is_new = editor.is_new;
        if is_new {
            self.profiles.push(updated.clone());
        } else if let Some(slot) = self.profiles.iter_mut().find(|p| p.id == updated.id) {
            *slot = updated.clone();
        }

        save_profiles(&self.profiles)
            .map_err(|e| format!("Erro ao gravar profiles.json: {e}"))?;

        self.selected_profile_id = Some(updated.id);
        Ok(if is_new {
            format!("Perfil '{}' criado.", updated.name)
        } else {
            format!("Perfil '{}' atualizado.", updated.name)
        })
    }

    fn delete_profile(&mut self, id: &str, actions: &mut Vec<SidebarAction>) {
        self.confirm_delete_id = None;
        self.profiles.retain(|p| p.id != id);
        if let Err(err) = delete_password(id) {
            actions.push(SidebarAction::Error(format!(
                "Aviso ao remover credencial: {err}"
            )));
        }
        if let Err(err) = save_profiles(&self.profiles) {
            actions.push(SidebarAction::Error(format!(
                "Erro ao salvar lista de perfis: {err}"
            )));
        }
        if self.selected_profile_id.as_deref() == Some(id) {
            self.selected_profile_id = self.profiles.first().map(|p| p.id.clone());
        }
    }
}

fn render_editor_fields(
    ui: &mut egui::Ui,
    editor: &mut ProfileEditor,
    palette: &ThemePalette,
) {
    egui::Grid::new("profile_editor_grid")
        .num_columns(2)
        .spacing([10.0, 8.0])
        .show(ui, |ui| {
            ui.label("Nome:");
            ui.add(
                egui::TextEdit::singleline(&mut editor.profile.name)
                    .desired_width(240.0),
            );
            ui.end_row();

            ui.label("Host:");
            ui.add(
                egui::TextEdit::singleline(&mut editor.profile.host)
                    .desired_width(240.0),
            );
            ui.end_row();

            ui.label("Porta:");
            ui.add(
                egui::TextEdit::singleline(&mut editor.port_text)
                    .desired_width(100.0),
            );
            ui.end_row();

            ui.label("Client ID:");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut editor.profile.client_id)
                        .desired_width(175.0),
                );
                if ui.button("Gerar").clicked() {
                    let short = uuid::Uuid::new_v4().to_string();
                    editor.profile.client_id = format!("mqttcorgi-{}", &short[..8]);
                }
            });
            ui.end_row();

            ui.label("Keep Alive (s):");
            ui.add(
                egui::TextEdit::singleline(&mut editor.keep_alive_text)
                    .desired_width(100.0),
            );
            ui.end_row();

            ui.label("Clean Session:");
            ui.checkbox(&mut editor.profile.clean_session, "Iniciar sessão limpa");
            ui.end_row();

            ui.label("Usuário:");
            ui.add(
                egui::TextEdit::singleline(&mut editor.username_text)
                    .hint_text("Opcional")
                    .desired_width(240.0),
            );
            ui.end_row();

            ui.label("Senha:");
            ui.add(
                egui::TextEdit::singleline(&mut editor.password_text)
                    .password(true)
                    .hint_text("Opcional")
                    .desired_width(240.0),
            );
            ui.end_row();

            ui.label("");
            ui.checkbox(
                &mut editor.profile.save_password,
                "Salvar senha no Credential Manager",
            );
            ui.end_row();
        });

    if let Some(err) = &editor.validation_error {
        ui.add_space(6.0);
        ui.label(
            RichText::new(err)
                .color(palette.status_error)
                .small(),
        );
    }
}
