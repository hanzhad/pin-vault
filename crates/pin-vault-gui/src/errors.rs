use pin_vault_core::{CoreError, OuterLayer};

/// Readiness status of the machine-bound outer encryption layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OuterLayerStatus {
    pub layer_name: String,
    pub ready: bool,
    pub custom_wrapper_configured: bool,
    pub summary: String,
    pub guidance: Option<String>,
}

/// Inspect the outer layer using only `outer.layer_name()` and non-secret env indicators.
///
/// Never calls `OuterLayer::wrap` or `OuterLayer::unwrap`.
pub fn probe_outer_layer_status(outer: &dyn OuterLayer) -> OuterLayerStatus {
    let custom_wrap = std::env::var("PIN_VAULT_WRAP").ok();
    probe_outer_layer_status_with_env(outer, custom_wrap.as_deref())
}

/// Pure helper for probing outer-layer readiness given an optional `PIN_VAULT_WRAP` value.
pub fn probe_outer_layer_status_with_env(
    outer: &dyn OuterLayer,
    pin_vault_wrap: Option<&str>,
) -> OuterLayerStatus {
    let layer_name = outer.layer_name().to_string();
    let has_wrap_env = pin_vault_wrap.is_some_and(|v| !v.trim().is_empty());
    let custom_wrapper_configured = layer_name == "PIN_VAULT_WRAP" || has_wrap_env;

    if layer_name == "headless-linux" && !custom_wrapper_configured {
        return OuterLayerStatus {
            layer_name,
            ready: false,
            custom_wrapper_configured: false,
            summary: "Outer layer unavailable (headless-linux)".to_string(),
            guidance: Some(
                "Set PIN_VAULT_WRAP to a wrapper executable (such as systemd-creds or secret-tool) before saving secrets."
                    .to_string(),
            ),
        };
    }

    if layer_name == "unsupported" && !custom_wrapper_configured {
        return OuterLayerStatus {
            layer_name,
            ready: false,
            custom_wrapper_configured: false,
            summary: "Outer layer unsupported on this platform".to_string(),
            guidance: Some(
                "Set PIN_VAULT_WRAP to a wrapper executable before saving secrets.".to_string(),
            ),
        };
    }

    let summary = if custom_wrapper_configured {
        "Outer layer ready (PIN_VAULT_WRAP)".to_string()
    } else {
        format!("Outer layer ready ({layer_name})")
    };

    OuterLayerStatus {
        layer_name,
        ready: true,
        custom_wrapper_configured,
        summary,
        guidance: None,
    }
}

fn clean_sentence(raw: &str) -> &str {
    raw.trim().trim_end_matches('.')
}

fn capitalize_sentence(raw: &str) -> String {
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => {
            let mut out = String::with_capacity(raw.len());
            for upper in first.to_uppercase() {
                out.push(upper);
            }
            out.push_str(chars.as_str());
            out
        }
        None => String::new(),
    }
}

/// Translate a `CoreError` into a concise, actionable, non-secret GUI message.
pub fn friendly_error_message(err: &CoreError) -> String {
    match err {
        CoreError::AuthFailed(msg) => {
            if msg.contains("no PIN") || msg.contains("no current PIN") {
                "Enter your vault PIN.".to_string()
            } else {
                "Incorrect PIN, or the entry file was tampered with or created on another machine."
                    .to_string()
            }
        }
        CoreError::OuterLayer(msg) => {
            if msg.contains("headless-linux") || msg.contains("no outer layer on this Linux system")
            {
                "Machine outer layer is unavailable. Set PIN_VAULT_WRAP to a wrapper executable and try again."
                    .to_string()
            } else if msg.contains("errSecInteractionNotAllowed") {
                "macOS Keychain is locked. Run 'security unlock-keychain', allow access in Keychain Access, or set PIN_VAULT_WRAP."
                    .to_string()
            } else if msg.contains("powershell.exe not reachable") {
                "WSL DPAPI cannot reach powershell.exe. Enable WSL interop or set PIN_VAULT_WRAP."
                    .to_string()
            } else {
                let clean = clean_sentence(msg);
                if clean.is_empty() {
                    "Machine outer layer failed.".to_string()
                } else {
                    format!("Machine outer layer failed: {clean}.")
                }
            }
        }
        CoreError::InvalidInput(msg) => {
            let clean = clean_sentence(msg);
            if msg.contains("entry name") {
                "Entry name must be 1 to 128 ASCII characters (letters, digits, '.', '_', '-'), starting with a letter or digit."
                    .to_string()
            } else if msg.contains("secret value must not be empty") {
                "Secret value must not be empty.".to_string()
            } else if msg.contains("secret value exceeds") {
                "Secret value exceeds the 65536-byte limit.".to_string()
            } else if msg.contains("description must be") {
                "Description must be 1 to 256 UTF-8 bytes.".to_string()
            } else if msg.contains("note") {
                "Note must be a single line of UTF-8 text without newline characters.".to_string()
            } else if msg.contains("kind") {
                "Kind must use lowercase letters, digits, '.', '_', or '-'.".to_string()
            } else if msg.contains("tag") {
                "Tags must use ASCII letters, digits, '.', '_', or '-'.".to_string()
            } else if msg.contains("unclosed single quote")
                || msg.contains("unclosed double quote")
                || msg.contains("trailing escape backslash")
            {
                "Receiver command has an unclosed quote or trailing escape backslash.".to_string()
            } else if msg.contains("not on PATH")
                || msg.contains("does not exist or is not")
                || msg.contains("receiver executable")
            {
                format!("Receiver command error: {clean}.")
            } else if msg.contains("PIN confirmation") {
                "PIN confirmation does not match.".to_string()
            } else if clean.is_empty() {
                "Check the entered fields and try again.".to_string()
            } else {
                format!("{}.", capitalize_sentence(clean))
            }
        }
        CoreError::NotFound(msg) => {
            let clean = clean_sentence(msg);
            if clean.is_empty() {
                "Requested vault entry or directory was not found.".to_string()
            } else {
                format!("{}.", capitalize_sentence(clean))
            }
        }
        CoreError::Io(msg) => {
            let clean = clean_sentence(msg);
            if clean.is_empty() {
                "Vault storage I/O failed. Check file permissions and disk space.".to_string()
            } else {
                format!("Vault storage I/O failed: {clean}.")
            }
        }
        CoreError::ReceiverFailed { entry, code } => match code {
            Some(c) => format!("Receiver for '{entry}' exited with status {c}."),
            None => format!("Receiver for '{entry}' terminated by signal or failed to start."),
        },
        CoreError::ReferentialIntegrity {
            secret_key,
            affected_receivers,
        } => format!(
            "Secret '{secret_key}' is still referenced by receivers: {}.",
            affected_receivers.join(", ")
        ),
        CoreError::ReceiverTimedOut {
            entry,
            timeout_secs,
        } => format!("Receiver for '{entry}' timed out after {timeout_secs} seconds."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    struct PanickingMockOuter(&'static str);

    impl OuterLayer for PanickingMockOuter {
        fn wrap(&self, _data: &[u8]) -> Result<Vec<u8>, CoreError> {
            panic!("OuterLayer::wrap must never be called by probe_outer_layer_status");
        }

        fn unwrap(&self, _data: &[u8]) -> Result<Zeroizing<Vec<u8>>, CoreError> {
            panic!("OuterLayer::unwrap must never be called by probe_outer_layer_status");
        }

        fn layer_name(&self) -> &'static str {
            self.0
        }
    }

    #[test]
    fn friendly_messages_cover_all_core_error_variants() {
        assert_eq!(
            friendly_error_message(&CoreError::AuthFailed("bad poly1305 tag".into())),
            "Incorrect PIN, or the entry file was tampered with or created on another machine."
        );
        assert_eq!(
            friendly_error_message(&CoreError::AuthFailed("no PIN given".into())),
            "Enter your vault PIN."
        );

        assert_eq!(
            friendly_error_message(&CoreError::OuterLayer(
                "no outer layer on this Linux system: set PIN_VAULT_WRAP".into()
            )),
            "Machine outer layer is unavailable. Set PIN_VAULT_WRAP to a wrapper executable and try again."
        );
        assert_eq!(
            friendly_error_message(&CoreError::OuterLayer("DPAPI failed".into())),
            "Machine outer layer failed: DPAPI failed."
        );

        assert!(friendly_error_message(&CoreError::InvalidInput(
            "entry name must be 1 to 128 ASCII characters".into()
        ))
        .contains("1 to 128"));
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(
                "secret value exceeds 65536 bytes".into()
            )),
            "Secret value exceeds the 65536-byte limit."
        );
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(
                "description must be 1 to 256 bytes".into()
            )),
            "Description must be 1 to 256 UTF-8 bytes."
        );
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(
                "note must be a single line".into()
            )),
            "Note must be a single line of UTF-8 text without newline characters."
        );
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(
                "mytool is not on PATH: give the receiver with its full path".into()
            )),
            "Receiver command error: mytool is not on PATH: give the receiver with its full path."
        );

        assert_eq!(
            friendly_error_message(&CoreError::NotFound("entry 'demo' not found".into())),
            "Entry 'demo' not found."
        );
        assert_eq!(
            friendly_error_message(&CoreError::Io("permission denied".into())),
            "Vault storage I/O failed: permission denied."
        );
        assert_eq!(
            friendly_error_message(&CoreError::ReceiverFailed {
                entry: "runner-pat".into(),
                code: Some(127),
            }),
            "Receiver for 'runner-pat' exited with status 127."
        );
        assert_eq!(
            friendly_error_message(&CoreError::ReceiverFailed {
                entry: "runner-pat".into(),
                code: None,
            }),
            "Receiver for 'runner-pat' terminated by signal or failed to start."
        );
    }

    #[test]
    fn probe_outer_layer_status_never_calls_wrap_or_unwrap() {
        let headless = PanickingMockOuter("headless-linux");
        let status_unready = probe_outer_layer_status_with_env(&headless, None);
        assert!(!status_unready.ready);
        assert!(!status_unready.custom_wrapper_configured);
        assert_eq!(status_unready.layer_name, "headless-linux");
        assert!(status_unready
            .guidance
            .as_deref()
            .is_some_and(|g| g.contains("PIN_VAULT_WRAP")));

        let status_with_wrap =
            probe_outer_layer_status_with_env(&headless, Some("/usr/local/bin/wrap"));
        assert!(status_with_wrap.ready);
        assert!(status_with_wrap.custom_wrapper_configured);
        assert!(status_with_wrap.guidance.is_none());

        let dpapi = PanickingMockOuter("windows-dpapi");
        let dpapi_status = probe_outer_layer_status_with_env(&dpapi, None);
        assert!(dpapi_status.ready);
        assert!(!dpapi_status.custom_wrapper_configured);
        assert_eq!(dpapi_status.summary, "Outer layer ready (windows-dpapi)");

        let custom = PanickingMockOuter("PIN_VAULT_WRAP");
        let custom_status = probe_outer_layer_status(&custom);
        assert!(custom_status.ready);
        assert!(custom_status.custom_wrapper_configured);

        let unsupported = PanickingMockOuter("unsupported");
        let unsupported_status = probe_outer_layer_status_with_env(&unsupported, None);
        assert!(!unsupported_status.ready);
        assert!(unsupported_status.guidance.is_some());
    }
}
