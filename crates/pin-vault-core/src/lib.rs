pub mod crypto;
pub mod delivery;
pub mod error;
pub mod memory;
pub mod meta;
pub mod model;
pub mod outer;
pub mod paths;
pub mod process;
pub mod storage;
pub mod terminal;

pub use delivery::{
    deliver_plan, deliver_secret_with_options, deliver_to_receivers,
    deliver_to_receivers_with_options, filter_receivers, format_delivery_label,
    plan_entry_delivery, DeliveryEvent, DeliveryFilter, DeliveryOptions, DeliveryOutputChunk,
    DeliveryPlan, OutputStream, PlannedTarget, ReceiverDeliveryResult, SkipReason,
    DEFAULT_MAX_OUTPUT_BYTES,
};
pub use error::{CoreError, CoreErrorKind, ExitCode};
pub use memory::{
    validate_receivers, DecryptedRecord, DerivedKey, PinBuffer, ReceiverSpec, SecretBytes,
    MAX_RECEIVERS, MAX_RECEIVER_TARGET_BYTES,
};
pub use meta::{
    validate_entry_name, EntryFormat, EntryMetadata, MetaStore, ReceiverMetadata, VaultEntryInfo,
};
pub use outer::{DefaultOuterLayer, OuterLayer};
pub use paths::resolve_vault_dir;
pub use process::{
    configure_no_window, format_receiver_argv, resolve_executable, tokenize_receiver,
    WINDOWS_CREATE_NO_WINDOW,
};
pub use storage::{
    decrypt_entry, encrypt_and_store_entry, encrypt_and_store_entry_receivers, remove_entry,
    repin_all, store_entry, verify_pin_any,
};
#[cfg(windows)]
pub use terminal::read_console_byte_with_timeout;
#[cfg(unix)]
pub use terminal::{read_fd_byte_blocking, read_fd_byte_with_timeout};
pub use terminal::{ConsoleVtGuard, FdByte, TerminalEchoGuard, TerminalRawGuard};
