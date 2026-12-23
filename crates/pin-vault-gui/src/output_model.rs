//! Leaf data types for captured receiver output and filtering.

use pin_vault_core::delivery::OutputStream;
use zeroize::Zeroizing;

/// Single captured receiver output line held in RAM only.
#[derive(Debug, Clone)]
pub struct OutputLine {
    pub label: String,
    pub stream: OutputStream,
    pub text: Zeroizing<String>,
}

/// Filter selection for `collapsible_output_box`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputFilter {
    All,
    Failed,
    Label(String),
}
