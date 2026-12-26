//! Zone B: Option C Unlock & Send to Apps and View Secret floating sheets.

use std::time::Instant;

use eframe::egui::{self, Align, Id, Layout, Margin, RichText};
use pin_vault_core::OuterLayer;

use crate::kit::icons::Icon;
use crate::kit::primitives::{
    alert_banner, clear_sensitive_memory, delivery_status_row, disclosure_card, field_error,
    filter_chip, floating_sheet, ghost_button, indeterminate_bar, primary_button,
    primary_button_with_icon, segmented_control, status_badge, surface_panel, tactile_pin_field,
    text_field, tonal_button, AlertTone, BadgeTone, DeliveryRowState,
};
use crate::kit::tokens::{
    font_body_sm, font_label_md, font_mono_sm, Palette, RADIUS_DEFAULT, SHEET_MAX_WIDTH,
    SPACE_COMPACT, SPACE_MD, SPACE_SM, SPACE_XS,
};
use crate::output_model::OutputLine;
use crate::state::{
    ActiveDialog, LogonDeliveryStatus, SecretDeliverer, UnlockScope, VaultUiState,
};
use crate::worker::UnlockEntryStatus;

const MAX_QUICK_TAG_CHIPS: usize = 5;

fn map_delivery_state(status: &LogonDeliveryStatus) -> (Option<&str>, DeliveryRowState) {
    match status {
        LogonDeliveryStatus::Delivering => (None, DeliveryRowState::Delivering),
        LogonDeliveryStatus::Delivered => (None, DeliveryRowState::Delivered),
        LogonDeliveryStatus::Skipped => (None, DeliveryRowState::Skipped),
        LogonDeliveryStatus::Failed(reason) => (Some(reason.as_str()), DeliveryRowState::Failed),
    }
}

fn unlock_header_and_cta(
    state: &VaultUiState,
    entry_count: usize,
) -> (String, String, &'static str, &'static str) {
    if state.unlock_live.summary.is_some() {
        return (
            "Unlock summary".to_owned(),
            "Review delivery outcomes for each connected app.".to_owned(),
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
                "Pipe 1 unlocked value directly to connected apps without using the clipboard."
                    .to_owned()
            } else {
                "Pipe unlocked values directly to connected apps without using the clipboard."
                    .to_owned()
            };
            (
                "Unlock & send to apps".to_owned(),
                subtitle,
                "Unlock & send",
                "Sending...",
            )
        }
        ActiveDialog::Unlock {
            scope: UnlockScope::ByTag,
            ..
        } => (
            "Unlock & send to apps".to_owned(),
            "Send unlocked values for entries that match a tag.".to_owned(),
            "Unlock & send",
            "Sending...",
        ),
        ActiveDialog::Unlock {
            scope: UnlockScope::ByTarget,
            ..
        } => (
            "Unlock & send to apps".to_owned(),
            "Send unlocked values to a specific connected app.".to_owned(),
            "Unlock & send",
            "Sending...",
        ),
        ActiveDialog::Unlock {
            scope: UnlockScope::Selected(name),
            ..
        } => {
            let subtitle =
                "Pipe this unlocked value directly to its connected apps without using the clipboard."
                    .to_owned();
            (
                format!("Unlock \"{name}\""),
                subtitle,
                "Unlock & send",
                "Sending...",
            )
        }
        ActiveDialog::Unlock {
            scope: UnlockScope::EntryTarget { entry, target },
            ..
        } => (
            format!("Send \"{entry}\" to {target}"),
            format!("Pipe \"{entry}\" directly to \"{target}\" without using the clipboard."),
            "Unlock & send",
            "Sending...",
        ),
        _ => (
            "Unlock & send to apps".to_owned(),
            "Enter your vault PIN to unlock and send values.".to_owned(),
            "Unlock & send",
            "Sending...",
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

fn render_output_disclosure(
    ctx: &egui::Context,
    ui: &mut egui::Ui,
    p: &Palette,
    lines: &[OutputLine],
    expanded: &mut bool,
) {
    let line_count = lines.len();
    let summary = if line_count == 0 {
        "No output".to_owned()
    } else if line_count == 1 {
        "1 line".to_owned()
    } else {
        format!("{line_count} lines")
    };
    disclosure_card(
        ui,
        p,
        Id::new("unlock_show_output_card"),
        Icon::Terminal,
        "Show output",
        &summary,
        expanded,
        |ui| {
            if lines.is_empty() {
                ui.label(
                    RichText::new("No output was returned.")
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
                return;
            }
            surface_panel(
                ui,
                p.elevated_surface_fill(),
                RADIUS_DEFAULT,
                Margin::same(SPACE_COMPACT as i8),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("unlock_output_lines")
                        .max_height(120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for line in lines {
                                let text = if line.label.is_empty() {
                                    line.text.as_str().to_owned()
                                } else {
                                    format!("[{}] {}", line.label, line.text.as_str())
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text)
                                            .font(font_mono_sm())
                                            .color(p.on_surface_variant),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                },
            );
            ui.add_space(SPACE_XS);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if tonal_button(ui, p, "Copy output", true).clicked() {
                        let copied = lines
                            .iter()
                            .map(|line| {
                                if line.label.is_empty() {
                                    line.text.as_str().to_owned()
                                } else {
                                    format!("[{}] {}", line.label, line.text.as_str())
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        ctx.copy_text(copied);
                    }
                });
            });
        },
    );
}

/// Render the Unlock & Send to Apps floating sheet (`Input` -> `Busy` -> `Summary`).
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

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_unlock"),
        &title,
        &subtitle,
        SHEET_MAX_WIDTH,
        !busy,
        |ui| {
            if has_summary {
                if let Some(ref summary) = state.unlock_live.summary {
                    ui.horizontal(|ui| {
                        status_badge(
                            ui,
                            p,
                            &format!("Sent {}", summary.delivered_count()),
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
                    ui.add_space(SPACE_SM);

                    render_field_label(ui, p, "Delivery status");
                    ui.add_space(SPACE_XS);
                    let rows_max_h = if state.unlock_live.output_expanded {
                        96.0
                    } else {
                        180.0
                    };
                    if !state.unlock_live.statuses.is_empty() {
                        egui::ScrollArea::vertical()
                            .id_salt("unlock_summary_rows")
                            .max_height(rows_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for (label, status) in &state.unlock_live.statuses {
                                    let (detail, row_state) = map_delivery_state(status);
                                    delivery_status_row(ui, p, label, detail, row_state);
                                    ui.add_space(SPACE_XS);
                                }
                            });
                    } else if !summary.outcomes.is_empty() {
                        egui::ScrollArea::vertical()
                            .id_salt("unlock_summary_fallback_rows")
                            .max_height(rows_max_h)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for item in &summary.outcomes {
                                    let (detail, row_state) = match &item.status {
                                        UnlockEntryStatus::Delivered => {
                                            (None, DeliveryRowState::Delivered)
                                        }
                                        UnlockEntryStatus::Skipped => {
                                            (None, DeliveryRowState::Skipped)
                                        }
                                        UnlockEntryStatus::Failed(reason) => {
                                            (Some(reason.as_str()), DeliveryRowState::Failed)
                                        }
                                    };
                                    delivery_status_row(
                                        ui,
                                        p,
                                        item.entry.as_str(),
                                        detail,
                                        row_state,
                                    );
                                    ui.add_space(SPACE_XS);
                                }
                            });
                    }
                }

                ui.add_space(SPACE_SM);
                render_output_disclosure(
                    ctx,
                    ui,
                    p,
                    state.unlock_live.output.lines(),
                    &mut state.unlock_live.output_expanded,
                );

                ui.add_space(SPACE_MD);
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
                    render_field_label(ui, p, "Entries to send");
                    let scope_idx = match scope {
                        UnlockScope::All => 0,
                        UnlockScope::ByTag => 1,
                        UnlockScope::ByTarget => 2,
                        _ => 0,
                    };
                    ui.add_enabled_ui(!busy, |ui| {
                        if let Some(next_idx) = segmented_control(
                            ui,
                            p,
                            &["All with apps", "By tag", "By app"],
                            scope_idx,
                        ) {
                            *scope = match next_idx {
                                1 => UnlockScope::ByTag,
                                2 => UnlockScope::ByTarget,
                                _ => UnlockScope::All,
                            };
                        }
                    });
                    ui.add_space(SPACE_COMPACT);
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
                                ui.add_space(SPACE_XS);
                                render_quick_tag_chips(ui, p, &available_tags, tag_input);
                            }
                        });
                        ui.add_space(SPACE_XS);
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
                        ui.add_space(SPACE_COMPACT);
                    }
                    UnlockScope::ByTarget => {
                        render_field_label(ui, p, "App name");
                        ui.add_enabled_ui(!busy, |ui| {
                            let _ = text_field(
                                ui,
                                p,
                                Id::new("unlock_modal_target"),
                                target_input,
                                "Enter connected app name",
                                false,
                                false,
                            );
                        });
                        ui.add_space(SPACE_XS);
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
                        ui.add_space(SPACE_COMPACT);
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
                ui.add_space(SPACE_SM);
                indeterminate_bar(ui, p, true);
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new(busy_msg.as_deref().unwrap_or("Sending..."))
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
            }

            if !state.unlock_live.statuses.is_empty() {
                ui.add_space(SPACE_SM);
                render_field_label(ui, p, "Delivery status");
                ui.add_space(SPACE_XS);
                egui::ScrollArea::vertical()
                    .id_salt("unlock_live_rows")
                    .max_height(132.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (label, status) in &state.unlock_live.statuses {
                            let (detail, row_state) = map_delivery_state(status);
                            delivery_status_row(ui, p, label, detail, row_state);
                            ui.add_space(SPACE_XS);
                        }
                    });
            }

            if !state.unlock_live.output.lines().is_empty() {
                ui.add_space(SPACE_XS);
                render_output_disclosure(
                    ctx,
                    ui,
                    p,
                    state.unlock_live.output.lines(),
                    &mut state.unlock_live.output_expanded,
                );
            }

            ui.add_space(SPACE_MD);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cta_label = if busy { busy_label } else { submit_label };
                    if primary_button_with_icon(ui, p, Icon::Send, cta_label, !busy).clicked()
                        && !busy
                    {
                        submit = true;
                    }
                    ui.add_space(SPACE_XS);
                    if ghost_button(ui, p, "Close", !busy).clicked() && !busy {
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

/// Render the View Secret PIN prompt floating sheet (`Input` -> `Busy`).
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

    let is_note = state.is_note_entry(&entry_name);
    let busy = state.is_dialog_busy();
    let busy_msg = state.dialog_busy_message().map(str::to_owned);
    let title = format!("View \"{entry_name}\"");
    let subtitle = if is_note {
        "Enter your vault PIN to unlock this note."
    } else {
        "Enter your vault PIN to reveal this value."
    };

    let mut submit = false;
    let mut close = false;
    let esc_pressed = !busy && ctx.input(|i| i.key_pressed(egui::Key::Escape));

    let outcome = floating_sheet(
        ctx,
        p,
        Id::new("modal_view_secret"),
        &title,
        subtitle,
        SHEET_MAX_WIDTH,
        !busy,
        |ui| {
            alert_banner(
                ui,
                p,
                AlertTone::Info,
                "Revealed values clear automatically after 30 seconds.",
            );
            ui.add_space(SPACE_SM);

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
                ui.add_space(SPACE_SM);
                indeterminate_bar(ui, p, true);
                ui.add_space(SPACE_XS);
                ui.label(
                    RichText::new(busy_msg.as_deref().unwrap_or("Decrypting..."))
                        .font(font_body_sm())
                        .color(p.on_surface_variant),
                );
            }

            ui.add_space(SPACE_MD);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cta_label = if busy {
                        "Decrypting..."
                    } else if is_note {
                        "Unlock"
                    } else {
                        "Decrypt"
                    };
                    if primary_button(ui, p, cta_label, !busy).clicked() && !busy {
                        submit = true;
                    }
                    ui.add_space(SPACE_XS);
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
