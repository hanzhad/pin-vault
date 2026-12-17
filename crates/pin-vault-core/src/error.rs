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

/// Core error type with deterministic CLI exit code mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreError {
    InvalidInput(String),
    NotFound(String),
    OuterLayer(String),
    AuthFailed(String),
    Io(String),
    ReceiverFailed { entry: String, code: Option<i32> },
}

impl CoreError {
    pub fn exit_code(&self) -> ExitCode {
        match self {
            Self::InvalidInput(_) => ExitCode::Usage,
            Self::NotFound(_) => ExitCode::NotFound,
            Self::OuterLayer(_) => ExitCode::OuterLayer,
            Self::AuthFailed(_) => ExitCode::AuthFailed,
            Self::Io(_) | Self::ReceiverFailed { .. } => ExitCode::ExecutionOrIo,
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
        }
    }
}

impl std::error::Error for CoreError {}

impl From<std::io::Error> for CoreError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}
