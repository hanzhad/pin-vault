use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Maximum entry name length in bytes.
pub const MAX_ENTRY_NAME_LEN: usize = 128;

/// Maximum metadata description length in bytes.
pub const MAX_DESCRIPTION_BYTES: usize = 256;

/// Supported vault entry formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryFormat {
    #[serde(rename = "pin-vault4")]
    PinVault4,
}

impl EntryFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PinVault4 => "pin-vault4",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pin-vault4" => Some(Self::PinVault4),
            _ => None,
        }
    }
}

/// Validate an entry name against `^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$`.
pub fn validate_entry_name(name: &str) -> Result<(), CoreError> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_ENTRY_NAME_LEN {
        return Err(CoreError::InvalidInput(
            "entry name must be 1 to 128 ASCII characters".into(),
        ));
    }
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(CoreError::InvalidInput(
            "entry name must start with an ASCII letter or digit".into(),
        ));
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(CoreError::InvalidInput(
            "entry name may only contain letters, digits, ., _, and -".into(),
        ));
    }
    Ok(())
}

/// Validate `kind` against `^[a-z0-9._-]+$`.
pub fn validate_kind(kind: &str) -> Result<(), CoreError> {
    if kind.is_empty()
        || !kind
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
    {
        return Err(CoreError::InvalidInput(
            "kind must match ^[a-z0-9._-]+$".into(),
        ));
    }
    Ok(())
}

/// Validate `description` (`<= 256` UTF-8 bytes, non-empty).
pub fn validate_description(description: &str) -> Result<(), CoreError> {
    if description.is_empty() || description.len() > MAX_DESCRIPTION_BYTES {
        return Err(CoreError::InvalidInput(format!(
            "description must be 1 to {MAX_DESCRIPTION_BYTES} bytes"
        )));
    }
    Ok(())
}

/// Validate one tag against `^[A-Za-z0-9._-]+$`.
pub fn validate_tag(tag: &str) -> Result<(), CoreError> {
    if tag.is_empty()
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(CoreError::InvalidInput(
            "tag must match ^[A-Za-z0-9._-]+$".into(),
        ));
    }
    Ok(())
}

/// Validate, deduplicate, and ASCII-sort a tag list.
pub fn normalize_tags(mut tags: Vec<String>) -> Result<Vec<String>, CoreError> {
    for tag in &tags {
        validate_tag(tag)?;
    }
    tags.sort();
    tags.dedup();
    Ok(tags)
}

/// Validate `expects` or `receiver_target` non-empty text.
pub fn validate_non_empty_label(label: &str, field: &str) -> Result<(), CoreError> {
    if label.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "{field} must not be empty"
        )));
    }
    Ok(())
}

/// Non-secret display metadata for one receiver stored in `<name>.meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiverMetadata {
    pub target: String,
    pub command: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// Non-secret metadata stored in `<name>.meta`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryMetadata {
    pub schema: u32,
    pub format: Option<String>,
    pub receiver_present: Option<bool>,
    #[serde(default)]
    pub receiver_command: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub expects: Option<String>,
    pub receiver_target: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receivers: Vec<ReceiverMetadata>,
}

impl EntryMetadata {
    /// Build validated schema-2 metadata for a `pin-vault4` entry.
    pub fn new_v2(
        receiver_present: bool,
        kind: Option<String>,
        description: Option<String>,
        tags: Vec<String>,
        expects: Option<String>,
        receiver_target: Option<String>,
    ) -> Result<Self, CoreError> {
        if let Some(ref k) = kind {
            validate_kind(k)?;
        }
        if let Some(ref d) = description {
            validate_description(d)?;
        }
        let tags = normalize_tags(tags)?;
        if let Some(ref e) = expects {
            validate_non_empty_label(e, "expects")?;
        }
        if let Some(ref rt) = receiver_target {
            validate_non_empty_label(rt, "receiver_target")?;
        }
        Ok(Self {
            schema: 2,
            format: Some(EntryFormat::PinVault4.as_str().to_string()),
            receiver_present: Some(receiver_present),
            receiver_command: None,
            kind,
            description,
            tags,
            expects,
            receiver_target,
            receivers: Vec::new(),
        })
    }

    /// Serialize metadata to UTF-8 JSON ending with `\n`.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, CoreError> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| CoreError::Io(format!("failed to serialize metadata: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Parse schema-2 JSON `.meta` bytes; return `None` when malformed.
    pub fn parse_bytes(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let trimmed = text.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let mut parsed: Self = serde_json::from_str(trimmed).ok()?;
        if parsed.schema != 2 {
            return None;
        }
        if let Some(ref k) = parsed.kind {
            validate_kind(k).ok()?;
        }
        if let Some(ref d) = parsed.description {
            validate_description(d).ok()?;
        }
        parsed.tags = normalize_tags(parsed.tags).ok()?;
        if let Some(ref e) = parsed.expects {
            validate_non_empty_label(e, "expects").ok()?;
        }
        if let Some(ref rt) = parsed.receiver_target {
            validate_non_empty_label(rt, "receiver_target").ok()?;
        }
        for recv in &mut parsed.receivers {
            recv.tags = normalize_tags(std::mem::take(&mut recv.tags)).ok()?;
        }
        Some(parsed)
    }
}

/// Non-secret summary for one vault entry returned by `list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultEntryInfo {
    pub name: String,
    pub format: Option<String>,
    pub receiver_present: Option<bool>,
    pub receiver_command: Option<String>,
    pub kind: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub expects: Option<String>,
    pub receiver_target: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receivers: Vec<ReceiverMetadata>,
}

impl VaultEntryInfo {
    /// Build entry summary from optional parsed metadata.
    pub fn from_meta(name: String, meta: Option<EntryMetadata>) -> Self {
        match meta {
            Some(m) => Self {
                name,
                format: m.format,
                receiver_present: m.receiver_present,
                receiver_command: m.receiver_command,
                kind: m.kind,
                description: m.description,
                tags: m.tags,
                expects: m.expects,
                receiver_target: m.receiver_target,
                receivers: m.receivers,
            },
            None => Self {
                name,
                format: None,
                receiver_present: None,
                receiver_command: None,
                kind: None,
                description: None,
                tags: Vec::new(),
                expects: None,
                receiver_target: None,
                receivers: Vec::new(),
            },
        }
    }

    /// Return true when `tag` matches an entry tag or any receiver tag.
    pub fn matches_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
            || self
                .receivers
                .iter()
                .any(|r| r.tags.iter().any(|t| t == tag))
    }
}

/// Read-only metadata scanner that never invokes `OuterLayer`.
pub struct MetaStore;

impl MetaStore {
    /// Read and parse `<name>.meta`, returning `None` if missing or malformed.
    pub fn read_entry_meta(vault_dir: &Path, name: &str) -> Option<EntryMetadata> {
        let meta_path = vault_dir.join(format!("{name}.meta"));
        let bytes = fs::read(meta_path).ok()?;
        EntryMetadata::parse_bytes(&bytes)
    }

    /// List all valid `.bin` entries sorted by ASCII name without decrypting.
    pub fn list_entries(vault_dir: &Path) -> Result<Vec<VaultEntryInfo>, CoreError> {
        if !vault_dir.exists() {
            return Ok(Vec::new());
        }
        let rd = fs::read_dir(vault_dir)?;
        let mut names = Vec::new();
        for item in rd {
            let entry = item?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = file_name.strip_suffix(".bin") else {
                continue;
            };
            if validate_entry_name(stem).is_err() {
                continue;
            }
            names.push(stem.to_string());
        }
        names.sort();
        let entries = names
            .into_iter()
            .map(|name| {
                let meta = Self::read_entry_meta(vault_dir, &name);
                VaultEntryInfo::from_meta(name, meta)
            })
            .collect();
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pv-meta-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn entry_name_validation_rules() {
        assert!(validate_entry_name("a").is_ok());
        assert!(validate_entry_name("ci-runners.prod_01").is_ok());
        assert!(validate_entry_name(&"a".repeat(128)).is_ok());

        assert!(validate_entry_name("").is_err());
        assert!(validate_entry_name(".hidden").is_err());
        assert!(validate_entry_name("-dash").is_err());
        assert!(validate_entry_name("_under").is_err());
        assert!(validate_entry_name("a/b").is_err());
        assert!(validate_entry_name("a\\b").is_err());
        assert!(validate_entry_name(&"a".repeat(129)).is_err());
    }

    #[test]
    fn metadata_validation_and_normalization() {
        let mut meta = EntryMetadata::new_v2(
            true,
            Some("api-key".into()),
            Some("Runner PAT".into()),
            vec!["prod".into(), "ci".into(), "prod".into()],
            Some("token on stdin".into()),
            Some("ci-runners".into()),
        )
        .unwrap();
        meta.receiver_command = Some("/usr/local/bin/ci-runners unlock".into());
        assert_eq!(meta.tags, vec!["ci", "prod"]);

        let json = meta.to_json_bytes().unwrap();
        let parsed = EntryMetadata::parse_bytes(&json).unwrap();
        assert_eq!(parsed, meta);

        // Existing v2 .meta without receiver_command remains valid.
        let minimal_v2 = br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"kind":"token","description":null,"tags":[],"expects":null,"receiver_target":null}"#;
        let parsed_minimal_v2 = EntryMetadata::parse_bytes(minimal_v2).unwrap();
        assert_eq!(parsed_minimal_v2.receiver_command, None);

        assert!(validate_kind("BadKind").is_err());
        assert!(validate_description(&"x".repeat(257)).is_err());
        assert!(validate_tag("bad tag").is_err());
    }

    #[test]
    fn reject_non_json_and_malformed_meta_safely() {
        assert!(EntryMetadata::parse_bytes(b"receiver_present=1\n").is_none());
        assert!(EntryMetadata::parse_bytes(b"corrupt{{{").is_none());
        assert!(EntryMetadata::parse_bytes(b"{\"schema\":1}").is_none());
    }

    #[test]
    fn list_entries_handles_missing_and_corrupt_meta() {
        let dir = temp_dir("list");
        fs::write(dir.join("zebra.bin"), b"opaque").unwrap();
        fs::write(dir.join("alpha.bin"), b"opaque").unwrap();
        fs::write(dir.join("alpha.meta"), b"not valid json").unwrap();
        fs::write(dir.join(".ignored.bin"), b"opaque").unwrap();

        let entries = MetaStore::list_entries(&dir).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[0].format, None);
        assert_eq!(entries[0].receiver_present, None);
        assert_eq!(entries[1].name, "zebra");
        assert_eq!(entries[1].format, None);
        assert_eq!(entries[1].receiver_present, None);

        let _ = fs::remove_dir_all(dir);
    }
}
