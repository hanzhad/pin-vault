pub mod crypto;
pub mod delivery;
pub mod error;
pub mod memory;
pub mod meta;
pub mod outer;
pub mod paths;
pub mod storage;

pub use delivery::{deliver_to_receivers, filter_receivers, ReceiverDeliveryResult};
pub use error::{CoreError, ExitCode};
#[cfg(windows)]
pub use memory::read_console_byte_with_timeout;
#[cfg(unix)]
pub use memory::{read_fd_byte_blocking, read_fd_byte_with_timeout};
pub use memory::{
    validate_receivers, ConsoleVtGuard, DecryptedRecord, DerivedKey, FdByte, PinBuffer,
    ReceiverSpec, SecretBytes, TerminalEchoGuard, TerminalRawGuard, MAX_RECEIVERS,
    MAX_RECEIVER_TARGET_BYTES,
};
pub use meta::{
    validate_entry_name, EntryFormat, EntryMetadata, MetaStore, ReceiverMetadata, VaultEntryInfo,
};
pub use outer::{DefaultOuterLayer, OuterLayer};
pub use paths::resolve_vault_dir;
pub use storage::{
    decrypt_entry, encrypt_and_store_entry, encrypt_and_store_entry_receivers, remove_entry,
    repin_all, store_entry, verify_pin_any,
};
