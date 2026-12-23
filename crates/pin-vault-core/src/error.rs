use std::fmt;

/// Standard process exit codes defined by pin-vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ExitCode {
    Success = 0,
    ExecutionOrIo = 1,
    Usage = 64,
    NotFound = 66,
    OuterLayer = 69,
    AuthFailed = 77,
}

impl ExitCode {
    pub fn as_i32(self) -> i32 {
        self as i32
    }
}

/// Typed error category for O(1) matching without substring inspection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreErrorKind {
    InvalidInput,
    NotFound,
    OuterLayer,
    AuthFailed,
    Io,
    ReceiverFailed,
    ReferentialIntegrity,
    ReceiverTimedOut,
}

/// Core error type with deterministic CLI exit code mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    InvalidInput(String),
    NotFound(String),
    OuterLayer(String),
    AuthFailed(String),
    Io(String),
    ReceiverFailed { entry: String, code: Option<i32> },
    ReferentialIntegrity { secret_key: String, affected_receivers: Vec<String> },
    ReceiverTimedOut { entry: String, timeout_secs: u64 },
}

impl CoreError {
    /// Return the typed error category in O(1) time.
    pub const fn kind(&self) -> CoreErrorKind {
        match self {
            Self::InvalidInput(_) => CoreErrorKind::InvalidInput,
            Self::NotFound(_) => CoreErrorKind::NotFound,
            Self::OuterLayer(_) => CoreErrorKind::OuterLayer,
            Self::AuthFailed(_) => CoreErrorKind::AuthFailed,
            Self::Io(_) => CoreErrorKind::Io,
            Self::ReceiverFailed { .. } => CoreErrorKind::ReceiverFailed,
            Self::ReferentialIntegrity { .. } => CoreErrorKind::ReferentialIntegrity,
            Self::ReceiverTimedOut { .. } => CoreErrorKind::ReceiverTimedOut,
        }
    }

    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidInput(_) | Self::ReferentialIntegrity { .. } => ExitCode::Usage,
            Self::NotFound(_) => ExitCode::NotFound,
            Self::OuterLayer(_) => ExitCode::OuterLayer,
            Self::AuthFailed(_) => ExitCode::AuthFailed,
            Self::Io(_) | Self::ReceiverFailed { .. } | Self::ReceiverTimedOut { .. } => {
                ExitCode::ExecutionOrIo
            }
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput(msg) => write!(f, "{msg}"),
            Self::NotFound(msg) => write!(f, "{msg}"),
            Self::OuterLayer(msg) => write!(f, "{msg}"),
            Self::AuthFailed(msg) => write!(f, "{msg}"),
            Self::Io(msg) => write!(f, "{msg}"),
            Self::ReceiverFailed { entry, code } => match code {
                Some(c) => write!(f, "{entry}: receiver exited with status {c}"),
                None => write!(f, "{entry}: receiver terminated by signal"),
            },
            Self::ReferentialIntegrity { secret_key, affected_receivers } => write!(
                f,
                "secret '{secret_key}' is referenced by receivers: {}",
                affected_receivers.join(", ")
            ),
            Self::ReceiverTimedOut { entry, timeout_secs } => {
                write!(f, "{entry}: receiver timed out after {timeout_secs}s")
            }
        }
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
