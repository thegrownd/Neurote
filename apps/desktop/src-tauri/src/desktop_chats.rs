//! Local-device persistent Chat AI history (`RFC-001 §7`, `NFR-PRIV-001`).
//!
//! Stores multi-thread conversation history exclusively inside the user's private local Desktop
//! folder (`%LOCALAPPDATA%\io.neuroute.desktop\local-chat-history.json`). Never writes prompts or
//! responses to PostgreSQL, gateway request logs, Prometheus metrics, or OpenTelemetry traces.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const CHAT_HISTORY_FILE: &str = "local-chat-history.json";
const MAX_THREADS: usize = 50;
const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;

/// Local-only Desktop chat history snapshot synchronized with `ChatSessionProvider`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalChatHistoryStore {
    #[serde(default = "default_schema_version")]
    pub version: u32,
    #[serde(default = "default_true")]
    pub save_history: bool,
    #[serde(default)]
    pub active_thread_id: Option<String>,
    #[serde(default)]
    pub threads: Vec<Value>,
}

const fn default_schema_version() -> u32 {
    1
}

const fn default_true() -> bool {
    true
}

impl Default for LocalChatHistoryStore {
    fn default() -> Self {
        Self {
            version: default_schema_version(),
            save_history: true,
            active_thread_id: None,
            threads: Vec::new(),
        }
    }
}

/// Loads local Desktop chat history cleanly, returning an empty default store if none exists yet.
pub fn load_local_chats(data_dir: &Path) -> LocalChatHistoryStore {
    let path = data_dir.join(CHAT_HISTORY_FILE);
    let Ok(raw) = fs::read_to_string(&path) else {
        return LocalChatHistoryStore::default();
    };
    serde_json::from_str::<LocalChatHistoryStore>(&raw).unwrap_or_default()
}

/// Atomically persists the local Desktop chat history store with bounded thread & byte caps.
pub fn save_local_chats(
    data_dir: &Path,
    mut store: LocalChatHistoryStore,
) -> Result<LocalChatHistoryStore, String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Gagal membuat folder data desktop untuk riwayat chat: {e}"))?;

    store.version = default_schema_version();
    if !store.save_history {
        store.threads.clear();
        store.active_thread_id = None;
    } else if store.threads.len() > MAX_THREADS {
        store.threads.truncate(MAX_THREADS);
    }

    let serialized = serde_json::to_string(&store)
        .map_err(|e| format!("Gagal memformat riwayat chat lokal: {e}"))?;
    if serialized.len() > MAX_PAYLOAD_BYTES {
        return Err(
            "Ukuran riwayat chat lokal melebihi batas maksimum 4 MB. Hapus sebagian percakapan lama."
                .to_owned(),
        );
    }

    let target = data_dir.join(CHAT_HISTORY_FILE);
    let tmp = data_dir.join(format!("{CHAT_HISTORY_FILE}.tmp"));
    fs::write(&tmp, serialized.as_bytes())
        .map_err(|e| format!("Gagal menulis file sementara riwayat chat lokal: {e}"))?;

    if fs::rename(&tmp, &target).is_err() {
        // On Windows, `rename` fails if the destination already exists; fall back safely.
        let _ = fs::remove_file(&tmp);
        fs::write(&target, serialized.as_bytes())
            .map_err(|e| format!("Gagal menyimpan riwayat chat lokal: {e}"))?;
    }

    Ok(store)
}

/// Removes the local Desktop chat history file completely.
pub fn clear_local_chats(data_dir: &Path) -> Result<(), String> {
    let target = data_dir.join(CHAT_HISTORY_FILE);
    match fs::remove_file(&target) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("Gagal menghapus riwayat chat lokal: {err}")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    #[test]
    fn saves_reloads_truncates_and_clears_local_chat_history_cleanly() {
        let dir = tempdir().unwrap();

        let empty = load_local_chats(dir.path());
        assert!(empty.save_history);
        assert!(empty.threads.is_empty());

        let store = LocalChatHistoryStore {
            version: 1,
            save_history: true,
            active_thread_id: Some("thread-1".to_owned()),
            threads: vec![json!({
                "id": "thread-1",
                "title": "Cek laptop saya",
                "turns": [
                    { "id": "u1", "role": "user", "content": "Halo" },
                    { "id": "a1", "role": "assistant", "content": "Siap!" }
                ]
            })],
        };

        let saved = save_local_chats(dir.path(), store).unwrap();
        assert_eq!(saved.threads.len(), 1);

        let reloaded = load_local_chats(dir.path());
        assert_eq!(reloaded.active_thread_id.as_deref(), Some("thread-1"));
        assert_eq!(reloaded.threads.len(), 1);

        // Overwrite works cleanly on Windows where target file already exists
        let updated = LocalChatHistoryStore {
            version: 1,
            save_history: true,
            active_thread_id: Some("thread-2".to_owned()),
            threads: (0..60).map(|i| json!({ "id": format!("t-{i}") })).collect(),
        };
        let saved_capped = save_local_chats(dir.path(), updated).unwrap();
        assert_eq!(saved_capped.threads.len(), MAX_THREADS);

        clear_local_chats(dir.path()).unwrap();
        assert!(load_local_chats(dir.path()).threads.is_empty());
    }
}
