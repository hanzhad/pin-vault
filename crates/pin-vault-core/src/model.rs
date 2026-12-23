use std::fmt;

use zeroize::{Zeroize, Zeroizing};

use crate::error::CoreError;
use crate::memory::{SecretBytes, MAX_RECEIVER_TARGET_BYTES};
use crate::meta::{normalize_tags, DeliveryPayloadMode, EntryFormat, SecretBinding};

/// One authenticated secret item inside a decrypted v3 entry record.
pub struct SecretItem {
    pub key: String,
    pub value: SecretBytes,
    pub note: Zeroizing<String>,
}

impl fmt::Debug for SecretItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Policy controlling receiver updates when deleting a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteSecretPolicy {
    Reject,
    UnlinkOnly,
    CascadeRemoveReceivers,
}

/// Authenticated v3 receiver specification with secret binding and payload mode.
#[derive(Clone, PartialEq, Eq)]
pub struct ReceiverSpec {
    pub target: String,
    pub argv: Vec<String>,
    pub tags: Vec<String>,
    pub binding: SecretBinding,
    pub payload_mode: DeliveryPayloadMode,
}

fn validate_receiver_fields(target: &str, argv: &[String]) -> Result<(), CoreError> {
    if argv.is_empty() || argv[0].is_empty() {
        return Err(CoreError::InvalidInput(
            "receiver argv must contain a non-empty program".into(),
        ));
    }
    if target.contains('\n') || target.contains('\r') || target.len() > MAX_RECEIVER_TARGET_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "receiver target must be a single line up to {MAX_RECEIVER_TARGET_BYTES} bytes"
        )));
    }
    Ok(())
}

impl ReceiverSpec {
    /// Validate and construct a receiver specification with default binding and payload mode.
    pub fn new(target: String, argv: Vec<String>, tags: Vec<String>) -> Result<Self, CoreError> {
        validate_receiver_fields(&target, &argv)?;
        let tags = normalize_tags(tags)?;
        Ok(Self {
            target,
            argv,
            tags,
            binding: SecretBinding::default(),
            payload_mode: DeliveryPayloadMode::Auto,
        })
    }
}

impl Drop for ReceiverSpec {
    fn drop(&mut self) {
        self.target.zeroize();
        self.argv.iter_mut().for_each(Zeroize::zeroize);
        self.tags.iter_mut().for_each(Zeroize::zeroize);
    }
}

impl fmt::Debug for ReceiverSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// AEAD-verified v3 entry record holding one or more named secrets.
pub struct DecryptedRecord {
    pub format: EntryFormat,
    pub secrets: Vec<SecretItem>,
    pub receivers: Vec<ReceiverSpec>,
    pub note: Zeroizing<String>,
}

impl DecryptedRecord {
    /// Look up a secret item by its exact key.
    pub fn secret_by_key(&self, key: &str) -> Option<&SecretItem> {
        self.secrets.iter().find(|item| item.key == key)
    }
}

impl fmt::Debug for DecryptedRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}
