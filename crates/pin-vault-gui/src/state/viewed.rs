use std::time::Instant;

use pin_vault_core::delivery::format_receiver_argv;
use pin_vault_core::meta::EntryFormat;
use pin_vault_core::DecryptedRecord;
use zeroize::{Zeroize, Zeroizing};

use super::{StatusBanner, VaultUiState, SECRET_AUTO_CLEAR_DURATION};

/// AEAD-verified receiver entry displayed in the S2b revealed secret panel.
pub struct VerifiedReceiverDisplay {
    pub target: String,
    pub tags: Vec<String>,
    pub command: Zeroizing<String>,
}

/// Decrypted secret held in zeroizing memory for the View Secret panel.
pub struct ViewedSecretState {
    pub entry_name: String,
    pub format: EntryFormat,
    pub secret_utf8: Option<Zeroizing<String>>,
    pub secret_len: usize,
    pub note: Zeroizing<String>,
    pub receiver_count: usize,
    pub receiver_command: Zeroizing<String>,
    pub verified_receivers: Vec<VerifiedReceiverDisplay>,
    pub revealed: bool,
    pub expires_at: Instant,
}

impl ViewedSecretState {
    pub(super) fn from_record(entry_name: String, rec: DecryptedRecord, now: Instant) -> Self {
        let secret_len = rec.secret.len();
        let secret_utf8 = std::str::from_utf8(rec.secret.as_bytes()).ok().map(|s| {
            let mut z = Zeroizing::new(String::with_capacity(s.len()));
            z.push_str(s);
            z
        });
        let mut note = Zeroizing::new(String::with_capacity(rec.note.len()));
        note.push_str(rec.note.as_str());
        let receiver_count = rec.receiver_argv.len();
        let receiver_command = Zeroizing::new(format_receiver_argv(&rec.receiver_argv));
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
