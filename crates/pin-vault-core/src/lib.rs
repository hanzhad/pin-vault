pub mod crypto;
pub mod delivery;
pub mod error;
pub mod legacy;
pub mod memory;
pub mod meta;
pub mod outer;
pub mod paths;
pub mod storage;

pub use error::{CoreError, ExitCode};
#[cfg(windows)]
pub use memory::read_console_byte_with_timeout;
#[cfg(unix)]
pub use memory::{read_fd_byte_blocking, read_fd_byte_with_timeout};
pub use memory::{
    ConsoleVtGuard, DecryptedRecord, DerivedKey, FdByte, PinBuffer, SecretBytes,
    TerminalEchoGuard, TerminalRawGuard,
};
pub use meta::{validate_entry_name, EntryFormat, EntryMetadata, MetaStore, VaultEntryInfo};
pub use outer::{DefaultOuterLayer, OuterLayer};
pub use paths::resolve_vault_dir;
pub use storage::{
    decrypt_entry, encrypt_and_store_entry, migrate_entries, remove_entry, repin_all,
    store_entry, verify_pin_any, MigrateReport,
};
