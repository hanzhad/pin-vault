use pin_vault_core::{CoreError, CoreErrorKind, OuterLayer};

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
    match err.kind() {
        CoreErrorKind::AuthFailed => {
            "Incorrect PIN, or the entry file was tampered with or created on another machine."
                .to_string()
        }
        CoreErrorKind::OuterLayer => match err {
            CoreError::OuterLayer(msg) if !clean_sentence(msg).is_empty() => {
                format!("Machine outer layer failed: {}.", clean_sentence(msg))
            }
            _ => "Machine outer layer failed.".to_string(),
        },
        CoreErrorKind::InvalidInput => match err {
            CoreError::InvalidInput(msg) if !clean_sentence(msg).is_empty() => {
                format!("{}.", capitalize_sentence(clean_sentence(msg)))
            }
            _ => "Check the entered fields and try again.".to_string(),
        },
        CoreErrorKind::NotFound => match err {
            CoreError::NotFound(msg) if !clean_sentence(msg).is_empty() => {
                format!("{}.", capitalize_sentence(clean_sentence(msg)))
            }
            _ => "Requested vault entry or directory was not found.".to_string(),
        },
        CoreErrorKind::Io => match err {
            CoreError::Io(msg) if !clean_sentence(msg).is_empty() => {
                format!("Vault storage I/O failed: {}.", clean_sentence(msg))
            }
            _ => "Vault storage I/O failed. Check file permissions and disk space.".to_string(),
        },
        CoreErrorKind::ReceiverFailed => match err {
            CoreError::ReceiverFailed {
                entry,
                code: Some(c),
            } => format!("Receiver for '{entry}' exited with status {c}."),
            CoreError::ReceiverFailed { entry, code: None } => {
                format!("Receiver for '{entry}' terminated by signal or failed to start.")
            }
            _ => "Receiver command failed.".to_string(),
        },
        CoreErrorKind::ReferentialIntegrity => match err {
            CoreError::ReferentialIntegrity {
                secret_key,
                affected_receivers,
            } => format!(
                "Secret '{secret_key}' is still referenced by receivers: {}.",
                affected_receivers.join(", ")
            ),
            _ => "Secret is still referenced by one or more receivers.".to_string(),
        },
        CoreErrorKind::ReceiverTimedOut => match err {
            CoreError::ReceiverTimedOut {
                entry,
                timeout_secs,
            } => format!("Receiver for '{entry}' timed out after {timeout_secs} seconds."),
            _ => "Receiver command timed out.".to_string(),
        },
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
            friendly_error_message(&CoreError::OuterLayer("DPAPI failed".into())),
            "Machine outer layer failed: DPAPI failed."
        );
        assert_eq!(
            friendly_error_message(&CoreError::OuterLayer(String::new())),
            "Machine outer layer failed."
        );
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(
                "entry name must be 1 to 128 ASCII characters".into()
            )),
            "Entry name must be 1 to 128 ASCII characters."
        );
        assert_eq!(
            friendly_error_message(&CoreError::InvalidInput(String::new())),
            "Check the entered fields and try again."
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
        assert_eq!(
            friendly_error_message(&CoreError::ReferentialIntegrity {
                secret_key: "token".into(),
                affected_receivers: vec!["deploy".into()],
            }),
            "Secret 'token' is still referenced by receivers: deploy."
        );
        assert_eq!(
            friendly_error_message(&CoreError::ReceiverTimedOut {
                entry: "runner-pat".into(),
                timeout_secs: 60,
            }),
            "Receiver for 'runner-pat' timed out after 60 seconds."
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
