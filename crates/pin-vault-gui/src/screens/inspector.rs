//! Zone B: Entry Inspector (S2a) and Viewed Secret Card (S2b) in a centered floating ModalSheet.

use std::time::Instant;

use eframe::egui::{self, Align, Id, Layout, Margin, PopupCloseBehavior, Rect, RichText};
use pin_vault_core::meta::{SecretMetadata, VaultEntryInfo, ATTR_LOGIN, ATTR_SERVICE};

use crate::kit::icons::{draw_icon, Icon};
use crate::kit::primitives::{
    countdown_bar, danger_tonal_button, ghost_button, ghost_button_with_icon, icon_button,
    modal_sheet, primary_button_with_icon, secondary_button_with_icon, status_badge, surface_panel,
    tonal_button, value_box, BadgeTone, ValueBoxAction,
};
use crate::kit::tokens::{
    font_body_sm, font_label_md, font_mono_md, font_mono_sm, font_title_sm, Palette,
    MODAL_DEFAULT_WIDTH, RADIUS_DEFAULT, RADIUS_MD, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::state::{ActiveDialog, StatusBanner, UnlockScope, VaultUiState, SECRET_AUTO_CLEAR_DURATION};

/// Outcome returned by `render_entry_inspector`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InspectorOutcome {
    pub rendered: bool,
    pub closed: bool,
    pub rect: Option<Rect>,
}

fn entry_subtitle(info: &VaultEntryInfo) -> String {
    if let Some(ref desc) = info.description {
        if !desc.trim().is_empty() {
            return desc.clone();
        }
    }
    if !info.receivers.is_empty() {
        let count = info.receivers.len();
        if count == 1 {
            "1 delivery receiver configured".to_owned()
        } else {
            format!("{count} delivery receivers configured")
        }
    } else if info.receiver_present == Some(true) {
        "Delivery receiver configured".to_owned()
    } else if info.receiver_present == Some(false) {
        "Secret only".to_owned()
    } else {
        "Vault entry".to_owned()
    }
}

/// Render the centered floating Entry Inspector (`S2a`) and optional Viewed Secret Card (`S2b`).
pub fn render_entry_inspector(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    now: Instant,
    dialog_focus_armed: &mut bool,
) -> InspectorOutcome {
    if !state.inspector_open && state.viewed_secret.is_none() {
        return InspectorOutcome::default();
    }
    let Some(info) = state.selected_entry_info().cloned() else {
        return InspectorOutcome::default();
    };

    let subtitle = entry_subtitle(&info);
    let can_close = matches!(state.active_dialog, ActiveDialog::None);
    let sheet_id = Id::new("pin_vault_entry_inspector");

    let outcome = modal_sheet(
        ctx,
        p,
        sheet_id,
        &info.name,
        &subtitle,
        MODAL_DEFAULT_WIDTH,
        can_close,
        |ui| {
            let is_login = state.is_login_entry(&info.name);
            let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();
            render_kind_and_tag_pills(ui, p, &info);
            render_action_row(ui, p, state, &info, dialog_focus_armed);

            if state.viewed_secret.is_some() {
                ui.add_space(SPACE_MD);
                render_viewed_secret_card(ctx, ui, p, state, now);
            }

            if is_login {
                ui.add_space(SPACE_MD);
                render_login_fields_section(ctx, ui, p, state, &info, dialog_focus_armed);
            } else {
                let secret_items = state.entry_secret_items(&info.name).to_vec();
                if secret_items.len() >= 2 {
                    ui.add_space(SPACE_MD);
                    render_secret_items_section(ui, p, &secret_items);
                }
            }

            if !is_login || has_receivers {
                ui.add_space(SPACE_MD);
                if let Some(target) = render_receivers_section(ui, p, &info) {
                    state.open_unlock_dialog(UnlockScope::EntryTarget {
                        entry: info.name.clone(),
                        target,
                    });
                    *dialog_focus_armed = true;
                }
            }
        },
    );

    if outcome.closed {
        state.inspector_open = false;
        state.clear_viewed_secret();
    }

    InspectorOutcome {
        rendered: true,
        closed: outcome.closed,
        rect: Some(outcome.rect),
    }
}

fn render_kind_and_tag_pills(ui: &mut egui::Ui, p: &Palette, info: &VaultEntryInfo) {
    if info.kind.is_none() && info.tags.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(ref kind) = info.kind {
            status_badge(ui, p, kind, BadgeTone::Neutral);
        }
        for tag in &info.tags {
            status_badge(ui, p, tag, BadgeTone::Tonal);
        }
    });
    ui.add_space(SPACE_MD);
}

fn render_action_row(
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    dialog_focus_armed: &mut bool,
) {
    let is_viewing = state
        .viewed_secret
        .as_ref()
        .is_some_and(|v| v.entry_name == info.name);
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();
    let is_composite = info.receivers.len() >= 2 || state.entry_secret_items(&info.name).len() >= 2;
    let popup_id = ui.make_persistent_id(("inspector_more_menu", &info.name));

    ui.horizontal_wrapped(|ui| {
        if has_receivers {
            if primary_button_with_icon(ui, p, Icon::Unlock, "Unlock & deliver", true).clicked() {
                state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                *dialog_focus_armed = true;
            }
            if is_composite
                && tonal_button(ui, p, "Unlock all", true).clicked()
            {
                state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                *dialog_focus_armed = true;
            }
            if !is_viewing
                && secondary_button_with_icon(ui, p, Icon::Eye, "View secret", true).clicked()
            {
                state.open_view_secret_prompt();
                *dialog_focus_armed = true;
            }
        } else {
            if !is_viewing
                && primary_button_with_icon(ui, p, Icon::Eye, "View secret", true).clicked()
            {
                state.open_view_secret_prompt();
                *dialog_focus_armed = true;
            }
            let secondary_unlock = match info.receiver_present {
                None => Some((Icon::Unlock, "Unlock & deliver")),
                Some(false) => Some((Icon::Shield, "Verify & unlock")),
                Some(true) => None,
            };
            if let Some((icon, label)) = secondary_unlock {
                if secondary_button_with_icon(ui, p, icon, label, true).clicked() {
                    state.open_unlock_dialog(UnlockScope::Selected(info.name.clone()));
                    *dialog_focus_armed = true;
                }
            }
        }

        let more_resp = icon_button(ui, p, Icon::MoreVert, "More actions", true);
        if more_resp.clicked() {
            ui.memory_mut(|mem| mem.toggle_popup(popup_id));
        }

        egui::popup::popup_below_widget(
            ui,
            popup_id,
            &more_resp,
            PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(176.0);
                if ghost_button_with_icon(ui, p, Icon::Edit, "Edit", true).clicked() {
                    state.open_update_dialog();
                    *dialog_focus_armed = true;
                    ui.memory_mut(|mem| mem.close_popup());
                }
                ui.add_space(SPACE_XS);
                if danger_tonal_button(ui, p, "Delete", true).clicked() {
                    state.open_remove_dialog();
                    *dialog_focus_armed = true;
                    ui.memory_mut(|mem| mem.close_popup());
                }
            },
        );
    });
}

fn render_viewed_secret_card(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    now: Instant,
) {
    let Some(ref view) = state.viewed_secret else {
        return;
    };

    let remaining = view.remaining_secs(now);
    let revealed = view.revealed;
    let secret_len = view.secret_len;
    let can_copy = view.secret_utf8.is_some();
    let note_text = view.note.as_str().to_owned();
    let verified: Vec<(String, Vec<String>, String)> = view
        .verified_receivers
        .iter()
        .map(|r| (r.target.clone(), r.tags.clone(), r.command.as_str().to_owned()))
        .collect();
    let multi_secrets: Vec<(String, String, bool, String)> = if view.secrets.len() > 1 {
        view.secrets
            .iter()
            .map(|item| {
                let display = if revealed {
                    item.secret_utf8
                        .as_ref()
                        .map(|s| s.as_str().to_owned())
                        .unwrap_or_else(|| format!("<binary secret: {} bytes>", item.secret_len))
                } else {
                    format!("•••••••••••• ({} bytes)", item.secret_len)
                };
                (
                    item.key.clone(),
                    display,
                    item.secret_utf8.is_some(),
                    item.note.as_str().to_owned(),
                )
            })
            .collect()
    } else {
        Vec::new()
    };
    let display_secret = if revealed {
        view.secret_utf8
            .as_ref()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_else(|| format!("<binary secret: {secret_len} bytes>"))
    } else {
        format!("•••••••••••• ({secret_len} bytes)")
    };
    let clipboard_secs = state.clipboard_remaining_secs(now);

    let mut clear_now = false;
    let mut toggle_reveal = false;
    let mut copy_secret = false;
    let mut copy_secret_key: Option<String> = None;

    surface_panel(
        ui,
        p.surface_container,
        RADIUS_MD,
        Margin::same(SPACE_MD as i8),
        |ui| {
            ui.horizontal(|ui| {
                draw_icon(ui, Icon::Shield, 16.0, p.success);
                ui.label(
                    RichText::new("Decrypted secret")
                        .font(font_title_sm())
                        .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ghost_button(ui, p, "Clear now", true).clicked() {
                        clear_now = true;
                    }
                });
            });

            ui.add_space(SPACE_SM);
            countdown_bar(
                ui,
                p,
                remaining,
                SECRET_AUTO_CLEAR_DURATION.as_secs(),
                &format!("Auto-clears in {remaining}s"),
            );

            ui.add_space(SPACE_SM);
            let reveal_action = if revealed {
                ValueBoxAction {
                    icon: Icon::EyeOff,
                    label: "Hide secret",
                    enabled: true,
                }
            } else {
                ValueBoxAction {
                    icon: Icon::Eye,
                    label: "Reveal secret",
                    enabled: true,
                }
            };
            if multi_secrets.is_empty() {
                let copy_action = ValueBoxAction {
                    icon: Icon::Copy,
                    label: "Copy secret",
                    enabled: can_copy,
                };
                let actions = [reveal_action, copy_action];
                if let Some(clicked_idx) = value_box(ui, p, &display_secret, true, &actions) {
                    match clicked_idx {
                        0 => toggle_reveal = true,
                        1 => copy_secret = true,
                        _ => {}
                    }
                }
            } else {
                for (key, display, item_can_copy, item_note) in &multi_secrets {
                    ui.label(
                        RichText::new(key)
                            .font(font_label_md())
                            .color(p.on_surface_variant),
                    );
                    let item_copy_action = ValueBoxAction {
                        icon: Icon::Copy,
                        label: "Copy secret",
                        enabled: *item_can_copy,
                    };
                    let actions = [reveal_action, item_copy_action];
                    if let Some(clicked_idx) = value_box(ui, p, display, true, &actions) {
                        match clicked_idx {
                            0 => toggle_reveal = true,
                            1 => copy_secret_key = Some(key.clone()),
                            _ => {}
                        }
                    }
                    if !*item_can_copy {
                        ui.add(
                            egui::Label::new(
                                RichText::new("Binary secret cannot be copied.")
                                    .font(font_body_sm())
                                    .color(p.warning),
                            )
                            .wrap(),
                        );
                    }
                    if !item_note.is_empty() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(item_note)
                                    .font(font_body_sm())
                                    .color(p.on_surface_variant),
                            )
                            .wrap(),
                        );
                    }
                    ui.add_space(SPACE_XS);
                }
            }

            if let Some(secs) = clipboard_secs {
                ui.add_space(SPACE_SM);
                status_badge(
                    ui,
                    p,
                    &format!("Copied · clipboard clears in {secs}s"),
                    BadgeTone::Success,
                );
            }

            if multi_secrets.is_empty() && !can_copy {
                ui.add_space(SPACE_XS);
                ui.add(
                    egui::Label::new(
                        RichText::new("Binary secret cannot be copied.")
                            .font(font_body_sm())
                            .color(p.warning),
                    )
                    .wrap(),
                );
            }

            if !note_text.is_empty() {
                ui.add_space(SPACE_SM);
                ui.label(
                    RichText::new("Encrypted note")
                        .font(font_label_md())
                        .color(p.on_surface_variant),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&note_text)
                            .font(font_body_sm())
                            .color(p.on_surface),
                    )
                    .wrap(),
                );
            }

            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("Verified receivers")
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.add_space(SPACE_XS);
            if verified.is_empty() {
                ui.label(
                    RichText::new("None (secret only)")
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
            } else {
                for (target, tags, cmd) in &verified {
                    surface_panel(
                        ui,
                        p.surface_container_low,
                        RADIUS_SM,
                        Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8),
                        |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let label = if target.is_empty() {
                                    "(default)"
                                } else {
                                    target.as_str()
                                };
                                ui.label(
                                    RichText::new(label)
                                        .font(font_mono_sm())
                                        .color(p.on_surface),
                                );
                                for tag in tags {
                                    status_badge(ui, p, tag, BadgeTone::Tonal);
                                }
                            });
                            ui.add(
                                egui::Label::new(
                                    RichText::new(cmd)
                                        .font(font_mono_sm())
                                        .color(p.on_surface_variant),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        },
                    );
                    ui.add_space(SPACE_XS);
                }
            }
        },
    );

    if clear_now {
        state.clear_viewed_secret();
    } else {
        if toggle_reveal {
            state.toggle_reveal_secret(now);
        }
        if let Some(key) = copy_secret_key {
            if let Some(text) = state.copy_viewed_secret_key(&key, now) {
                ctx.copy_text(text);
            }
        } else if copy_secret {
            if let Some(text) = state.copy_viewed_secret(now) {
                ctx.copy_text(text);
            }
        }
    }
}

fn render_login_fields_section(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    info: &VaultEntryInfo,
    dialog_focus_armed: &mut bool,
) {
    let service = state
        .entry_attribute(&info.name, ATTR_SERVICE)
        .map(str::to_owned);
    let login = state
        .entry_attribute(&info.name, ATTR_LOGIN)
        .map(str::to_owned);

    if let Some(val) = service {
        render_copyable_attr_row(ctx, ui, p, state, "Site / Service", &val);
        ui.add_space(SPACE_SM);
    }
    if let Some(val) = login {
        render_copyable_attr_row(ctx, ui, p, state, "Login / Email", &val);
        ui.add_space(SPACE_SM);
    }

    surface_panel(
        ui,
        p.surface_container,
        RADIUS_DEFAULT,
        Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
        |ui| {
            ui.label(
                RichText::new("Password")
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("••••••••")
                        .font(font_mono_md())
                        .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tonal_button(ui, p, "Show / Copy Password (PIN)", true).clicked() {
                        state.open_view_secret_prompt();
                        *dialog_focus_armed = true;
                    }
                });
            });
        },
    );
}

fn render_copyable_attr_row(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    state: &mut VaultUiState,
    label: &str,
    value: &str,
) {
    surface_panel(
        ui,
        p.surface_container,
        RADIUS_DEFAULT,
        Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
        |ui| {
            ui.label(
                RichText::new(label)
                    .font(font_label_md())
                    .color(p.on_surface_variant),
            );
            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(value)
                        .font(font_mono_md())
                        .color(p.on_surface),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tonal_button(ui, p, "Copy", true).clicked() {
                        ctx.copy_text(value.to_owned());
                        state.status_banner = Some(StatusBanner::info(format!("{label} copied.")));
                    }
                });
            });
        },
    );
}

fn render_secret_items_section(ui: &mut egui::Ui, p: &Palette, items: &[SecretMetadata]) {
    ui.label(
        RichText::new("Secrets")
            .font(font_title_sm())
            .color(p.on_surface),
    );
    ui.add_space(SPACE_SM);
    ui.horizontal_wrapped(|ui| {
        for item in items {
            status_badge(ui, p, &item.key, BadgeTone::Neutral);
        }
    });
}

fn render_receivers_section(
    ui: &mut egui::Ui,
    p: &Palette,
    info: &VaultEntryInfo,
) -> Option<String> {
    let mut deliver_target = None;
    let has_receivers = info.receiver_present == Some(true) || !info.receivers.is_empty();

    if has_receivers || info.receiver_present.is_none() {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Receivers")
                    .font(font_title_sm())
                    .color(p.on_surface),
            );
            if !info.receivers.is_empty() {
                let count = info.receivers.len();
                let count_text = if count == 1 {
                    "1 target".to_owned()
                } else {
                    format!("{count} targets")
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(count_text)
                            .font(font_mono_sm())
                            .color(p.on_surface_variant),
                    );
                });
            }
        });
        ui.add_space(SPACE_SM);

        if !info.receivers.is_empty() {
            for recv in &info.receivers {
                surface_panel(
                    ui,
                    p.surface_container,
                    RADIUS_DEFAULT,
                    Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
                    |ui| {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::Receiver, 16.0, p.primary);
                            let label = if recv.target.is_empty() {
                                "(default)"
                            } else {
                                recv.target.as_str()
                            };
                            ui.label(
                                RichText::new(label)
                                    .font(font_mono_md())
                                    .color(p.on_surface),
                            );
                            for tag in &recv.tags {
                                status_badge(ui, p, tag, BadgeTone::Tonal);
                            }
                            if !recv.target.is_empty() {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if tonal_button(ui, p, "Deliver", true).clicked() {
                                        deliver_target = Some(recv.target.clone());
                                    }
                                });
                            }
                        });

                        ui.add_space(SPACE_XS);
                        surface_panel(
                            ui,
                            p.surface_container_lowest,
                            RADIUS_SM,
                            Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8),
                            |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&recv.command)
                                            .font(font_mono_sm())
                                            .color(p.on_surface),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            },
                        );
                    },
                );
                ui.add_space(SPACE_SM);
            }
        } else if let Some(ref cmd) = info.receiver_command {
            surface_panel(
                ui,
                p.surface_container,
                RADIUS_DEFAULT,
                Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
                |ui| {
                    if let Some(ref target) = info.receiver_target {
                        ui.horizontal(|ui| {
                            draw_icon(ui, Icon::Receiver, 16.0, p.primary);
                            ui.label(
                                RichText::new(target)
                                    .font(font_mono_md())
                                    .color(p.on_surface),
                            );
                        });
                        ui.add_space(SPACE_XS);
                    }
                    surface_panel(
                        ui,
                        p.surface_container_lowest,
                        RADIUS_SM,
                        Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(cmd)
                                        .font(font_mono_sm())
                                        .color(p.on_surface),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        },
                    );
                },
            );
            ui.add_space(SPACE_SM);
        }

        ui.horizontal(|ui| {
            draw_icon(ui, Icon::Shield, 14.0, p.success);
            ui.add(
                egui::Label::new(
                    RichText::new("Verified from encrypted file on unlock")
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                )
                .wrap(),
            );
        });

        if let Some(ref exp) = info.expects {
            ui.add_space(SPACE_XS);
            ui.add(
                egui::Label::new(
                    RichText::new(format!("Expects: {exp}"))
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                )
                .wrap(),
            );
        }
    } else {
        surface_panel(
            ui,
            p.surface_container_low,
            RADIUS_DEFAULT,
            Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8),
            |ui| {
                ui.horizontal(|ui| {
                    draw_icon(ui, Icon::Key, 16.0, p.on_surface_variant);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Secret only — no delivery command configured.")
                                .font(font_body_sm())
                                .color(p.on_surface_variant),
                        )
                        .wrap(),
                    );
                });
            },
        );
    }

    deliver_target
}
