//! Zone B: Unlock and View Secret PIN prompt modals using Tactile Vault primitives.

use std::time::Instant;

use eframe::egui::{self, Align, Id, Layout, RichText};
use pin_vault_core::OuterLayer;

use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, collapsible_output_box, field_error, filter_chip,
    ghost_button, indeterminate_bar, live_delivery_list, modal_sheet, primary_button, status_badge,
    tactile_pin_field, text_field, AlertTone, BadgeTone, DeliveryRow, DeliveryRowState,
};
use crate::kit::tokens::{
    font_body_sm, font_label_md, Palette, MODAL_DEFAULT_WIDTH, SPACE_SM, SPACE_XS,
};
use crate::state::{
    ActiveDialog, LogonDeliveryStatus, SecretDeliverer, UnlockScope, VaultUiState,
};
use crate::worker::UnlockEntryStatus;

const MAX_QUICK_TAG_CHIPS: usize = 5;

fn map_delivery_rows<'a>(statuses: &'a [(String, LogonDeliveryStatus)]) -> Vec<DeliveryRow<'a>> {
    statuses
        .iter()
        .map(|(label, status)| match status {
            LogonDeliveryStatus::Delivering => DeliveryRow {
                label: label.as_str(),
                detail: None,
                state: DeliveryRowState::Delivering,
            },
            LogonDeliveryStatus::Delivered => DeliveryRow {
                label: label.as_str(),
                detail: None,
                state: DeliveryRowState::Delivered,
            },
            LogonDeliveryStatus::Skipped => DeliveryRow {
                label: label.as_str(),
                detail: None,
                state: DeliveryRowState::Skipped,
            },
            LogonDeliveryStatus::Failed(reason) => DeliveryRow {
                label: label.as_str(),
                detail: Some(reason.as_str()),
                state: DeliveryRowState::Failed,
            },
        })
        .collect()
}

fn unlock_header_and_cta(
    state: &VaultUiState,
    entry_count: usize,
) -> (String, String, &'static str, &'static str) {
    if state.unlock_live.summary.is_some() {
        return (
            "Unlock summary".to_owned(),
            "Review delivery outcomes and captured receiver output.".to_owned(),
            "Done",
            "Done",
        );
    }

    match &state.active_dialog {
        ActiveDialog::Unlock {
            scope: UnlockScope::All,
            ..
        } => {
            let subtitle = if entry_count == 1 {
                "Decrypt and deliver 1 vault entry.".to_owned()
            } else {
                format!("Decrypt and deliver all {entry_count} vault entries.")
            };
            ("Unlock vault".to_owned(), subtitle, "Unlock", "Unlocking...")
        }
        ActiveDialog::Unlock {
            scope: UnlockScope::ByTag,
            ..
        } => (
            "Unlock by tag".to_owned(),
            "Decrypt and deliver entries that match a tag.".to_owned(),
            "Unlock",
            "Unlocking...",
        ),
        ActiveDialog::Unlock {
            scope: UnlockScope::ByTarget,
            ..
        } => (
            "Unlock by target".to_owned(),
            "Decrypt and deliver entries configured for a receiver target.".to_owned(),
            "Unlock",
            "Unlocking...",
        ),
        ActiveDialog::Unlock {
            scope: UnlockScope::Selected(name),
            ..
        } => {
            let has_receiver = state
                .entries
                .iter()
                .find(|entry| entry.name == *name)
                .is_some_and(|entry| entry.receiver_present != Some(false));
            let subtitle = if has_receiver {
                "Enter your vault PIN to decrypt and deliver to configured receivers.".to_owned()
            } else {
                "Enter your vault PIN to verify the encrypted payload and run any receiver."
                    .to_owned()
            };
            (
                format!("Unlock \"{name}\""),
                subtitle,
                "Unlock & deliver",
                "Unlocking...",
            )
        }
        ActiveDialog::Unlock {
            scope: UnlockScope::EntryTarget { entry, target },
            ..
        } => (
            format!("Deliver \"{entry}\" to {target}"),
            format!("Decrypt \"{entry}\" and deliver only to receiver target \"{target}\"."),
            "Deliver",
            "Delivering...",
        ),
        _ => (
            "Unlock vault".to_owned(),
            "Enter your vault PIN to decrypt entries.".to_owned(),
            "Unlock",
            "Unlocking...",
        ),
    }
}

fn render_field_label(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .font(font_label_md())
            .color(p.on_surface_variant),
    );
}

fn render_quick_tag_chips(
    ui: &mut egui::Ui,
    p: &Palette,
    available_tags: &[String],
    tag_input: &mut String,
) {
    if available_tags.is_empty() {
        return;
    }
    let max_w = ui.available_width().max(120.0);
    let mut used_w = 0.0_f32;
    ui.horizontal(|ui| {
        for (idx, tag) in available_tags.iter().take(MAX_QUICK_TAG_CHIPS).enumerate() {
            let est_w = (tag.chars().count() as f32 * 7.5 + 24.0).max(44.0);
            if idx > 0 && used_w + est_w + SPACE_SM > max_w {
                break;
            }
            if filter_chip(ui, p, tag, tag_input.trim() == tag.as_str()).clicked() {
                *tag_input = tag.clone();
            }
            used_w += est_w + SPACE_SM;
        }
    });
}

/// Render the Unlock modal (`Input` -> `Busy` -> `Summary`) when active.
#[allow(clippy::too_many_arguments)]
pub fn render_unlock_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
) {
    if !matches!(state.active_dialog, ActiveDialog::Unlock { .. }) {
        return;
    }

    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_owned);
    let available_tags = state.available_tags();
    let entry_count = state.entries.len();
    let (title, subtitle, submit_label, busy_label) = unlock_header_and_cta(state, entry_count);
    let has_summary = state.unlock_live.summary.is_some();

    let mut submit = false;
    let mut close = false;
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape));

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_unlock"),
        &title,
        &subtitle,
        MODAL_DEFAULT_WIDTH,
        !busy,
        |ui| {
            if has_summary {
                if let Some(ref summary) = state.unlock_live.summary {
                    ui.horizontal(|ui| {
                        status_badge(
                            ui,
                            p,
                            &format!("Delivered {}", summary.delivered_count()),
                            BadgeTone::Success,
                        );
                        if summary.skipped_count() > 0 {
                            status_badge(
                                ui,
                                p,
                                &format!("Skipped {}", summary.skipped_count()),
                                BadgeTone::Neutral,
                            );
                        }
                        if summary.failed_count() > 0 {
                            status_badge(
                                ui,
                                p,
                                &format!("Failed {}", summary.failed_count()),
                                BadgeTone::Error,
                            );
                        }
                    });
                    ui.add_space(SPACE_XS);

                    let rows_max_h = if state.unlock_live.output_expanded {
                        52.0
                    } else {
                        148.0
                    };
                    if !state.unlock_live.statuses.is_empty() {
                        let rows = map_delivery_rows(&state.unlock_live.statuses);
                        egui::ScrollArea::vertical()
                            .id_salt("unlock_summary_rows")
                            .max_height(rows_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                live_delivery_list(ui, p, &rows);
                            });
                    } else if !summary.outcomes.is_empty() {
                        let fallback_rows: Vec<DeliveryRow<'_>> = summary
                            .outcomes
                            .iter()
                            .map(|item| match &item.status {
                                UnlockEntryStatus::Delivered => DeliveryRow {
                                    label: item.entry.as_str(),
                                    detail: None,
                                    state: DeliveryRowState::Delivered,
                                },
                                UnlockEntryStatus::Skipped => DeliveryRow {
                                    label: item.entry.as_str(),
                                    detail: None,
                                    state: DeliveryRowState::Skipped,
                                },
                                UnlockEntryStatus::Failed(reason) => DeliveryRow {
                                    label: item.entry.as_str(),
                                    detail: Some(reason.as_str()),
                                    state: DeliveryRowState::Failed,
                                },
                            })
                            .collect();
                        egui::ScrollArea::vertical()
                            .id_salt("unlock_summary_fallback_rows")
                            .max_height(rows_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                live_delivery_list(ui, p, &fallback_rows);
                            });
                    }
                }

                if let Some(copied) = collapsible_output_box(
                    ui,
                    p,
                    Id::new("unlock_modal_output"),
                    "Delivery output",
                    state.unlock_live.output.lines(),
                    &mut state.unlock_live.output_filter,
                    &mut state.unlock_live.output_expanded,
                ) {
                    ctx.copy_text(copied);
                }

                ui.add_space(SPACE_XS);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, p, "Done", true).clicked() {
                            close = true;
                        }
                    });
                });
                return;
            }

            let entries = &state.entries;
            let target_input = &mut state.unlock_live.target_input;
            let pin_revealed = &mut state.dialog_pin_revealed;

            if let ActiveDialog::Unlock {
                ref mut scope,
                ref mut tag_input,
                ref mut pin,
                ref error,
            } = state.active_dialog
            {
                let is_batch = matches!(
                    scope,
                    UnlockScope::All | UnlockScope::ByTag | UnlockScope::ByTarget
                );
                if is_batch {
                    ui.add_enabled_ui(!busy, |ui| {
                        ui.horizontal(|ui| {
                            if filter_chip(
                                ui,
                                p,
                                &format!("All ({entry_count})"),
                                matches!(scope, UnlockScope::All),
                            )
                            .clicked()
                            {
                                *scope = UnlockScope::All;
                            }
                            if filter_chip(ui, p, "By tag", matches!(scope, UnlockScope::ByTag))
                                .clicked()
                            {
                                *scope = UnlockScope::ByTag;
                            }
                            if filter_chip(
                                ui,
                                p,
                                "By target",
                                matches!(scope, UnlockScope::ByTarget),
                            )
                            .clicked()
                            {
                                *scope = UnlockScope::ByTarget;
                            }
                        });
                    });
                    ui.add_space(SPACE_XS);
                }

                match scope {
                    UnlockScope::ByTag => {
                        render_field_label(ui, p, "Tag");
                        ui.add_enabled_ui(!busy, |ui| {
                            let _ = text_field(
                                ui,
                                p,
                                Id::new("unlock_modal_tag"),
                                tag_input,
                                "Enter tag name",
                                false,
                                false,
                            );
                            if !available_tags.is_empty() {
                                render_quick_tag_chips(ui, p, &available_tags, tag_input);
                            }
                        });
                        let trimmed = tag_input.trim();
                        let matched = entries
                            .iter()
                            .filter(|entry| !trimmed.is_empty() && entry.matches_tag(trimmed))
                            .count();
                        let unit = if matched == 1 { "entry" } else { "entries" };
                        let tone = if matched > 0 {
                            BadgeTone::Tonal
                        } else {
                            BadgeTone::Neutral
                        };
                        status_badge(ui, p, &format!("Matches: {matched} {unit}"), tone);
                        ui.add_space(SPACE_XS);
                    }
                    UnlockScope::ByTarget => {
                        render_field_label(ui, p, "Receiver target");
                        ui.add_enabled_ui(!busy, |ui| {
                            let _ = text_field(
                                ui,
                                p,
                                Id::new("unlock_modal_target"),
                                target_input,
                                "Enter receiver target name",
                                true,
                                false,
                            );
                        });
                        let trimmed = target_input.trim();
                        let matched = entries
                            .iter()
                            .filter(|entry| {
                                !trimmed.is_empty()
                                    && entry.receivers.iter().any(|recv| recv.target == trimmed)
                            })
                            .count();
                        let unit = if matched == 1 { "entry" } else { "entries" };
                        let tone = if matched > 0 {
                            BadgeTone::Tonal
                        } else {
                            BadgeTone::Neutral
                        };
                        status_badge(ui, p, &format!("Matches: {matched} {unit}"), tone);
                        ui.add_space(SPACE_XS);
                    }
                    UnlockScope::All
                    | UnlockScope::Selected(_)
                    | UnlockScope::EntryTarget { .. } => {}
                }

                render_field_label(ui, p, "Vault PIN");
                ui.add_enabled_ui(!busy, |ui| {
                    let pin_resp = tactile_pin_field(
                        ui,
                        p,
                        Id::new("unlock_modal_pin"),
                        pin,
                        pin_revealed,
                        "Enter vault PIN",
                        take_focus && !busy,
                        error.is_some(),
                    );
                    if !busy
                        && pin_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        submit = true;
                    }
                });

                field_error(ui, p, error.as_deref());
            }

            if busy {
                ui.add_space(SPACE_XS);
                indeterminate_bar(ui, p, true);
                ui.label(
                    RichText::new(busy_msg.as_deref().unwrap_or("Unlocking..."))
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
                if !state.unlock_live.statuses.is_empty() {
                    let rows = map_delivery_rows(&state.unlock_live.statuses);
                    egui::ScrollArea::vertical()
                        .id_salt("unlock_busy_rows")
                        .max_height(104.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            live_delivery_list(ui, p, &rows);
                        });
                }
            }

            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cta_label = if busy { busy_label } else { submit_label };
                    if primary_button(ui, p, cta_label, !busy).clicked() && !busy {
                        submit = true;
                    }
                    ui.add_space(SPACE_SM);
                    if ghost_button(ui, p, "Cancel", !busy).clicked() && !busy {
                        close = true;
                    }
                });
            });
        },
    );

    if outcome.closed {
        close = true;
    }

    if submit && !busy {
        clear_sensitive_memory(ctx);
        if state.has_async_outer() {
            if !state.start_unlock_async(Some(ctx.clone())) {
                *dialog_focus_armed = true;
            }
        } else if state.submit_unlock_dialog(outer, deliverer).is_err() {
            *dialog_focus_armed = true;
        }
    } else if (close || esc_pressed) && !busy {
        state.close_dialog();
        clear_sensitive_memory(ctx);
    }
}

/// Render the View Secret PIN prompt modal (`Input` -> `Busy`) when active.
#[allow(clippy::too_many_arguments)]
pub fn render_view_secret_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    now: Instant,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
) {
    let entry_name = match &state.active_dialog {
        ActiveDialog::ViewSecretPrompt { entry_name, .. } => entry_name.clone(),
        _ => return,
    };

    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_owned);
    let title = format!("View \"{entry_name}\"");
    let subtitle = "Enter your vault PIN to decrypt this secret.";

    let mut submit = false;
    let mut close = false;
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape));

    let outcome = modal_sheet(
        ctx,
        p,
        Id::new("modal_view_secret"),
        &title,
        subtitle,
        MODAL_DEFAULT_WIDTH,
        !busy,
        |ui| {
            alert_banner(
                ui,
                p,
                AlertTone::Info,
                "Decrypted secrets clear automatically after 30 seconds.",
            );
            ui.add_space(SPACE_XS);

            let pin_revealed = &mut state.dialog_pin_revealed;
            if let ActiveDialog::ViewSecretPrompt {
                ref mut pin,
                ref error,
                ..
            } = state.active_dialog
            {
                render_field_label(ui, p, "Vault PIN");
                ui.add_enabled_ui(!busy, |ui| {
                    let pin_resp = tactile_pin_field(
                        ui,
                        p,
                        Id::new("view_secret_modal_pin"),
                        pin,
                        pin_revealed,
                        "Enter vault PIN",
                        take_focus && !busy,
                        error.is_some(),
                    );
                    if !busy
                        && pin_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                    {
                        submit = true;
                    }
                });

                field_error(ui, p, error.as_deref());
            }

            if busy {
                ui.add_space(SPACE_XS);
                indeterminate_bar(ui, p, true);
                ui.label(
                    RichText::new(busy_msg.as_deref().unwrap_or("Decrypting..."))
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
            }

            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cta_label = if busy { "Decrypting..." } else { "Decrypt" };
                    if primary_button(ui, p, cta_label, !busy).clicked() && !busy {
                        submit = true;
                    }
                    ui.add_space(SPACE_SM);
                    if ghost_button(ui, p, "Cancel", !busy).clicked() && !busy {
                        close = true;
                    }
                });
            });
        },
    );

    if outcome.closed {
        close = true;
    }

    if submit && !busy {
        clear_sensitive_memory(ctx);
        if state.has_async_outer() {
            if !state.start_reveal_async(Some(ctx.clone())) {
                *dialog_focus_armed = true;
            }
        } else if state.submit_view_secret_prompt(outer, now).is_err() {
            *dialog_focus_armed = true;
        }
    } else if (close || esc_pressed) && !busy {
        state.close_dialog();
        clear_sensitive_memory(ctx);
    }
}

/// Dispatch whichever unlock or view-secret modal is currently active.
#[allow(clippy::too_many_arguments)]
pub fn render_unlock_or_view_modal(
    ctx: &egui::Context,
    state: &mut VaultUiState,
    p: &Palette,
    outer: &dyn OuterLayer,
    deliverer: &dyn SecretDeliverer,
    now: Instant,
    take_focus: bool,
    dialog_focus_armed: &mut bool,
) {
    match state.active_dialog {
        ActiveDialog::Unlock { .. } => render_unlock_modal(
            ctx,
            state,
            p,
            outer,
            deliverer,
            take_focus,
            dialog_focus_armed,
        ),
        ActiveDialog::ViewSecretPrompt { .. } => render_view_secret_modal(
            ctx,
            state,
            p,
            outer,
            now,
            take_focus,
            dialog_focus_armed,
        ),
        _ => {}
    }
}
