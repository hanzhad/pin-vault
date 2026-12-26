use std::time::Instant;

use pin_vault_core::delivery::format_receiver_argv;
use pin_vault_core::meta::EntryFormat;
use pin_vault_core::model::DecryptedRecord as ModelDecryptedRecord;
use zeroize::{Zeroize, Zeroizing};

use super::{StatusBanner, VaultUiState, SECRET_AUTO_CLEAR_DURATION};

/// AEAD-verified receiver entry displayed in the S2b revealed secret panel.
pub struct VerifiedReceiverDisplay {
    pub target: String,
    pub tags: Vec<String>,
    pub command: Zeroizing<String>,
}

/// One decrypted secret item held in zeroizing memory for the View Secret panel.
pub struct ViewedSecretItem {
    pub key: String,
    pub secret_utf8: Option<Zeroizing<String>>,
    pub secret_len: usize,
    pub note: Zeroizing<String>,
}

/// Decrypted secret held in zeroizing memory for the View Secret panel.
pub struct ViewedSecretState {
    pub entry_name: String,
    pub format: EntryFormat,
    pub secret_utf8: Option<Zeroizing<String>>,
    pub secret_len: usize,
    pub secrets: Vec<ViewedSecretItem>,
    pub note: Zeroizing<String>,
    pub receiver_count: usize,
    pub receiver_command: Zeroizing<String>,
    pub verified_receivers: Vec<VerifiedReceiverDisplay>,
    pub revealed: bool,
    pub expires_at: Instant,
}

impl ViewedSecretState {
    /// Build view state from a v3 composite `model::DecryptedRecord`.
    pub fn from_v3_record(
        entry_name: String,
        rec: ModelDecryptedRecord,
        now: Instant,
    ) -> Self {
        let secrets: Vec<ViewedSecretItem> = rec
            .secrets
            .iter()
            .map(|item| {
                let item_len = item.value.len();
                let item_utf8 = std::str::from_utf8(item.value.as_bytes()).ok().map(|s| {
                    let mut z = Zeroizing::new(String::with_capacity(s.len()));
                    z.push_str(s);
                    z
                });
                let mut item_note = Zeroizing::new(String::with_capacity(item.note.len()));
                item_note.push_str(item.note.as_str());
                ViewedSecretItem {
                    key: item.key.clone(),
                    secret_utf8: item_utf8,
                    secret_len: item_len,
                    note: item_note,
                }
            })
            .collect();
        let (secret_utf8, secret_len) = match secrets.first() {
            Some(first) => (
                first.secret_utf8.as_ref().map(|s| {
                    let mut z = Zeroizing::new(String::with_capacity(s.len()));
                    z.push_str(s.as_str());
                    z
                }),
                first.secret_len,
            ),
            None => (None, 0),
        };
        let mut note = Zeroizing::new(String::with_capacity(rec.note.len()));
        note.push_str(rec.note.as_str());
        let first_argv = rec
            .receivers
            .first()
            .map(|r| r.argv.as_slice())
            .unwrap_or(&[]);
        let receiver_count = first_argv.len();
        let receiver_command = Zeroizing::new(format_receiver_argv(first_argv));
        let verified_receivers = rec
            .receivers
            .iter()
            .map(|r| VerifiedReceiverDisplay {
                target: r.target.clone(),
                tags: r.tags.clone(),
                command: Zeroizing::new(format_receiver_argv(&r.argv)),
            })
            .collect();
        Self {
            entry_name,
            format: rec.format,
            secret_utf8,
            secret_len,
            secrets,
            note,
            receiver_count,
            receiver_command,
            verified_receivers,
            revealed: false,
            expires_at: now + SECRET_AUTO_CLEAR_DURATION,
        }
    }

    /// Return remaining seconds until automatic secret clearance.
    pub fn remaining_secs(&self, now: Instant) -> u64 {
        self.expires_at.saturating_duration_since(now).as_secs()
    }

    /// Zeroize sensitive strings explicitly.
    pub fn clear_secrets(&mut self) {
        if let Some(ref mut s) = self.secret_utf8 {
            s.zeroize();
        }
        self.secret_utf8 = None;
        for item in &mut self.secrets {
            if let Some(ref mut s) = item.secret_utf8 {
                s.zeroize();
            }
            item.secret_utf8 = None;
            item.note.zeroize();
        }
        self.secrets.clear();
        self.note.zeroize();
        self.receiver_command.zeroize();
        for recv in &mut self.verified_receivers {
            recv.command.zeroize();
        }
        self.verified_receivers.clear();
        self.receiver_count = 0;
        self.revealed = false;
    }
}

impl Drop for ViewedSecretState {
    fn drop(&mut self) {
        self.clear_secrets();
    }
}

impl VaultUiState {
    /// Toggle masked/revealed state for the active viewed secret and reset its 30s deadline on reveal.
    pub fn toggle_reveal_secret(&mut self, now: Instant) {
        if let Some(ref mut view) = self.viewed_secret {
            view.revealed = !view.revealed;
            if view.revealed {
                view.expires_at = now + SECRET_AUTO_CLEAR_DURATION;
            }
        }
    }

    /// Copy the viewed UTF-8 secret to clipboard and schedule a 30-second clipboard clear.
    pub fn copy_viewed_secret(&mut self, now: Instant) -> Option<String> {
        let view = self.viewed_secret.as_ref()?;
        let Some(ref text) = view.secret_utf8 else {
            self.status_banner = Some(StatusBanner::error(
                "Binary secret cannot be copied as UTF-8 text.",
            ));
            return None;
        };
        self.clipboard_dirty = true;
        self.clipboard_clear_at = Some(now + SECRET_AUTO_CLEAR_DURATION);
        self.status_banner = Some(StatusBanner::info(
            "Secret copied to clipboard. Clipboard clears in 30 seconds.",
        ));
        Some((**text).clone())
    }

    /// Copy the viewed note body to clipboard and schedule a 30-second clipboard clear.
    pub fn copy_viewed_note(&mut self, now: Instant) -> Option<String> {
        let entry_name = self.viewed_secret.as_ref()?.entry_name.clone();
        let is_note = self.is_note_entry(&entry_name);
        let text = {
            let view = self.viewed_secret.as_ref()?;
            if is_note {
                match view.secret_utf8.as_ref() {
                    Some(t) => (**t).clone(),
                    None => {
                        self.status_banner = Some(StatusBanner::error(
                            "Binary note cannot be copied as UTF-8 text.",
                        ));
                        return None;
                    }
                }
            } else if !view.note.is_empty() {
                (*view.note).clone()
            } else {
                return None;
            }
        };
        self.clipboard_dirty = true;
        self.clipboard_clear_at = Some(now + SECRET_AUTO_CLEAR_DURATION);
        self.status_banner = Some(StatusBanner::info(
            "Note copied to clipboard. Clipboard clears in 30 seconds.",
        ));
        Some(text)
    }

    /// Copy one viewed UTF-8 secret item by `key` and schedule a 30-second clipboard clear.
    pub fn copy_viewed_secret_key(&mut self, key: &str, now: Instant) -> Option<String> {
        let view = self.viewed_secret.as_ref()?;
        let item = view.secrets.iter().find(|s| s.key == key)?;
        let Some(ref text) = item.secret_utf8 else {
            self.status_banner = Some(StatusBanner::error(
                "Binary secret cannot be copied as UTF-8 text.",
            ));
            return None;
        };
        self.clipboard_dirty = true;
        self.clipboard_clear_at = Some(now + SECRET_AUTO_CLEAR_DURATION);
        self.status_banner = Some(StatusBanner::info(format!(
            "Copied '{key}' to clipboard. Clipboard clears in 30 seconds."
        )));
        Some((**text).clone())
    }

    /// Clear and zeroize the viewed secret immediately.
    pub fn clear_viewed_secret(&mut self) {
        if let Some(mut view) = self.viewed_secret.take() {
            view.clear_secrets();
        }
    }

    pub(super) fn request_clipboard_wipe(&mut self) {
        self.clipboard_dirty = false;
        self.clipboard_clear_at = None;
        self.pending_clipboard_wipe = true;
        self.clipboard_wipe_count += 1;
    }

    /// Consume the pending clipboard-wipe request so the UI can clear the OS clipboard.
    pub fn take_clipboard_wipe_request(&mut self) -> bool {
        let pending = self.pending_clipboard_wipe;
        self.pending_clipboard_wipe = false;
        pending
    }

    /// Immediately clear any viewed secret and request an OS clipboard wipe.
    pub fn wipe_clipboard_now(&mut self) {
        self.clear_viewed_secret();
        self.request_clipboard_wipe();
        self.status_banner = Some(StatusBanner::info(
            "Cleared viewed secret and requested clipboard wipe.",
        ));
    }

    /// Return remaining seconds before the clipboard auto-clears, if dirty.
    pub fn clipboard_remaining_secs(&self, now: Instant) -> Option<u64> {
        if !self.clipboard_dirty {
            return None;
        }
        self.clipboard_clear_at
            .map(|deadline| deadline.saturating_duration_since(now).as_secs())
    }
}
