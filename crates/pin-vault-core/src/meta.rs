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
    #[serde(rename = "pin-vault1")]
    PinVault1,
    #[serde(rename = "pin-vault2")]
    PinVault2,
    #[serde(rename = "pin-vault3")]
    PinVault3,
    #[serde(rename = "pin-vault4")]
    PinVault4,
}

impl EntryFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PinVault1 => "pin-vault1",
            Self::PinVault2 => "pin-vault2",
            Self::PinVault3 => "pin-vault3",
            Self::PinVault4 => "pin-vault4",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pin-vault1" => Some(Self::PinVault1),
            "pin-vault2" => Some(Self::PinVault2),
            "pin-vault3" => Some(Self::PinVault3),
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
        })
    }

    /// Serialize metadata to UTF-8 JSON ending with `\n`.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, CoreError> {
        let mut out = serde_json::to_vec_pretty(self)
            .map_err(|e| CoreError::Io(format!("failed to serialize metadata: {e}")))?;
        out.push(b'\n');
        Ok(out)
    }

    /// Parse v2 JSON or v1 INI `.meta` bytes; return `None` when malformed.
    pub fn parse_bytes(bytes: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(bytes).ok()?;
        let trimmed = text.trim();
        if trimmed.starts_with('{') {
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
            return Some(parsed);
        }

        parse_v1_ini_meta(text)
    }
}

fn parse_v1_ini_meta(text: &str) -> Option<EntryMetadata> {
    let mut receiver_present: Option<bool> = None;
    let mut format: Option<String> = None;

    for raw_line in text.lines() {
        if let Some(val) = raw_line.strip_prefix("receiver_present=") {
            if receiver_present.is_some() {
                return None;
            }
            receiver_present = match val {
                "1" => Some(true),
                "0" => Some(false),
                _ => return None,
            };
        } else {
            let val = raw_line.strip_prefix("format=")?;
            if val.is_empty() {
                return None;
            }
            format = Some(val.to_string());
        }
    }

    receiver_present?;
    Some(EntryMetadata {
        schema: 1,
        format,
        receiver_present,
        receiver_command: None,
        kind: None,
        description: None,
        tags: Vec::new(),
        expects: None,
        receiver_target: None,
    })
}

/// Non-secret summary for one vault entry returned by `list` and `status`.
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
            },
        }
    }

    /// Return true when `.meta` is missing, malformed, or not `pin-vault4`.
    pub fn is_legacy(&self) -> bool {
        self.format.as_deref() != Some(EntryFormat::PinVault4.as_str())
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
        let legacy_v2 = br#"{"schema":2,"format":"pin-vault4","receiver_present":true,"kind":"token","description":null,"tags":[],"expects":null,"receiver_target":null}"#;
        let parsed_legacy_v2 = EntryMetadata::parse_bytes(legacy_v2).unwrap();
        assert_eq!(parsed_legacy_v2.receiver_command, None);

        assert!(validate_kind("BadKind").is_err());
        assert!(validate_description(&"x".repeat(257)).is_err());
        assert!(validate_tag("bad tag").is_err());
    }

    #[test]
    fn parse_v1_and_malformed_meta_safely() {
        let v1 = b"receiver_present=1\nformat=pin-vault3\n";
        let parsed = EntryMetadata::parse_bytes(v1).unwrap();
        assert_eq!(parsed.schema, 1);
        assert_eq!(parsed.receiver_present, Some(true));
        assert_eq!(parsed.format.as_deref(), Some("pin-vault3"));

        let v1_no_recv = b"receiver_present=0\n";
        let parsed_no_recv = EntryMetadata::parse_bytes(v1_no_recv).unwrap();
        assert_eq!(parsed_no_recv.receiver_present, Some(false));
        assert_eq!(parsed_no_recv.format, None);

        assert!(EntryMetadata::parse_bytes(b"corrupt{{{").is_none());
        assert!(EntryMetadata::parse_bytes(b"receiver_present=2\n").is_none());
        assert!(EntryMetadata::parse_bytes(b"receiver_present=1\nunknown=x\n").is_none());
    }

    #[test]
    fn list_entries_handles_missing_and_corrupt_meta() {
        let dir = temp_dir("list");
        fs::write(dir.join("zebra.bin"), b"opaque").unwrap();
        fs::write(dir.join("alpha.bin"), b"opaque").unwrap();
        fs::write(dir.join("alpha.meta"), b"not valid json or ini").unwrap();
        fs::write(dir.join(".ignored.bin"), b"opaque").unwrap();

        let entries = MetaStore::list_entries(&dir).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "alpha");
        assert_eq!(entries[0].receiver_present, None);
        assert!(entries[0].is_legacy());
        assert_eq!(entries[1].name, "zebra");
        assert_eq!(entries[1].receiver_present, None);
        assert!(entries[1].is_legacy());

        let _ = fs::remove_dir_all(dir);
    }
}
