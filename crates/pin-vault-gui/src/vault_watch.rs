use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

/// Default polling interval for background vault directory checks.
pub const DEFAULT_WATCH_INTERVAL: Duration = Duration::from_millis(500);

const STOP_SLICE: Duration = Duration::from_millis(50);

/// File metadata stamp used to detect external vault entry changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultFileStamp {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// Snapshot of regular `.bin` and `.meta` files inside a vault directory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultSnapshot {
    pub files: BTreeMap<String, VaultFileStamp>,
}

/// Capture a deterministic snapshot of regular `.bin` and `.meta` files in `vault_dir`.
pub fn capture_vault_snapshot(vault_dir: &Path) -> VaultSnapshot {
    let mut files = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(vault_dir) else {
        return VaultSnapshot { files };
    };
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.ends_with(".bin") && !name.ends_with(".meta") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        files.insert(
            name,
            VaultFileStamp {
                len: meta.len(),
                modified: meta.modified().ok(),
            },
        );
    }
    VaultSnapshot { files }
}

/// Background polling watcher that reports changed vault snapshots over a channel.
pub struct VaultWatcher {
    rx: Receiver<VaultSnapshot>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl VaultWatcher {
    /// Spawn a background thread that polls `vault_dir` and sends changed snapshots.
    pub fn spawn(
        vault_dir: PathBuf,
        initial: VaultSnapshot,
        interval: Duration,
        ctx: Option<egui::Context>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let join = thread::Builder::new()
            .name("pin-vault-watch".to_string())
            .spawn(move || {
                let mut last = initial;
                loop {
                    let mut waited = Duration::ZERO;
                    while waited < interval {
                        if stop_flag.load(Ordering::Relaxed) {
                            return;
                        }
                        let step = interval.saturating_sub(waited).min(STOP_SLICE);
                        thread::sleep(step);
                        waited = waited.saturating_add(step);
                    }
                    if stop_flag.load(Ordering::Relaxed) {
                        return;
                    }
                    let next = capture_vault_snapshot(&vault_dir);
                    if next != last {
                        last = next.clone();
                        if tx.send(next).is_err() {
                            return;
                        }
                        if let Some(ref c) = ctx {
                            c.request_repaint();
                        }
                    }
                }
            })
            .ok();

        Self { rx, stop, join }
    }

    /// Drain pending snapshots and return the most recent one, if any.
    pub fn poll_latest(&self) -> Option<VaultSnapshot> {
        let mut latest = None;
        while let Ok(snapshot) = self.rx.try_recv() {
            latest = Some(snapshot);
        }
        latest
    }
}

impl Drop for VaultWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}
