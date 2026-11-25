//! Recovery, backups, and erasure.
use std::path::{Path, PathBuf};

use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use super::require_sensitive_authorization;
use crate::{documents::crypto, storage, AppState};

/// Runs `work` with the app's state on a blocking thread: copying, validating, and vacuuming a
/// whole database takes long, and an async worker must not wait on it.
async fn blocking<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || work(&app.state::<AppState>()))
        .await
        .map_err(|_| "The backup stopped unexpectedly".to_string())?
}

#[tauri::command]
pub(crate) async fn recover_finance_state(
    restore: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let _refresh = state.refresh.lock().await;
    let snapshot = blocking(&app, move |state| state.storage()?.recover(restore)).await?;
    super::finance::settings_replaced(&app);
    Ok(snapshot)
}

/// A passphrase lets a backup's documents open on another Mac; a short one would be guessed.
fn document_passphrase(passphrase: Option<String>) -> Result<Option<String>, String> {
    match passphrase.filter(|passphrase| !passphrase.is_empty()) {
        Some(passphrase) if passphrase.chars().count() < 8 => {
            Err("Use a passphrase of at least 8 characters".into())
        }
        passphrase => Ok(passphrase),
    }
}

#[tauri::command]
pub(crate) async fn export_finance_backup(
    path: String,
    passphrase: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let passphrase = document_passphrase(passphrase)?;
    require_sensitive_authorization(&state)?;
    blocking(&app, move |state| {
        let key = crypto::keychain_key(false)?;
        state
            .storage()?
            .export_backup(&PathBuf::from(path), key.as_ref(), passphrase.as_deref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn inspect_finance_backup(
    path: String,
    app: AppHandle,
) -> Result<storage::BackupInfo, String> {
    blocking(&app, move |state| {
        let key = crypto::keychain_key(false)?;
        state
            .storage()?
            .inspect_backup(&PathBuf::from(path), key.as_ref())
    })
    .await
}

/// The data a restore installed, and how many of its documents' originals only another Mac's
/// key opens.
#[derive(serde::Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "RestoredBackup")]
pub(crate) struct Restored {
    #[ts(type = "import('./FinanceSnapshot').FinanceSnapshot")]
    snapshot: Value,
    locked_documents: usize,
}

#[tauri::command]
pub(crate) async fn restore_finance_backup(
    path: String,
    passphrase: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Restored, String> {
    let _refresh = state.refresh.lock().await;
    require_sensitive_authorization(&state)?;
    let restored = blocking(&app, move |state| {
        // A Mac without a document key gets one, so the backup's documents can be sealed again.
        let key = crypto::keychain_key(true)?;
        let mut storage = state.storage()?;
        let locked_documents = storage.import_backup(
            &PathBuf::from(path),
            key.as_ref(),
            passphrase
                .as_deref()
                .filter(|passphrase| !passphrase.is_empty()),
        )?;
        Ok(Restored {
            snapshot: storage.snapshot()?,
            locked_documents,
        })
    })
    .await?;
    super::finance::settings_replaced(&app);
    Ok(restored)
}

/// Clears the finance database, its retained copies, and every cache; Keychain credentials
/// stay until removed on their own.
#[tauri::command]
pub(crate) async fn erase_finance_state(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let _refresh = state.refresh.lock().await;
    require_sensitive_authorization(&state)?;
    let directory = app
        .path()
        .app_data_dir()
        .map_err(|_| "App data directory unavailable")?;
    let snapshot =
        erase_everything(&state, &directory, crate::event_calendar::remove_events).await?;
    super::finance::settings_replaced(&app);
    Ok(snapshot)
}

/// Erases what Brief wrote. First the copies outside its folder, while settings still name
/// them: its events in the Brief calendar (through `remove_events`), whose titles carry
/// amounts, and the readable folder. Then the caches, then the finance data and every copy of
/// it, then what memory holds. A calendar that can't be reached doesn't stop it: the erased
/// snapshot's warnings say the events are still there.
async fn erase_everything<Removing: std::future::Future<Output = Result<(), String>>>(
    state: &AppState,
    directory: &Path,
    remove_events: impl FnOnce(String) -> Removing,
) -> Result<Value, String> {
    let (calendar, folder) = {
        let storage = state.storage()?;
        storage.ensure_writable()?;
        let settings = &storage.data.settings;
        (settings.calendar_id.clone(), settings.data_folder.clone())
    };
    state.stop_market_streams()?;
    let mut warnings = Vec::new();
    if let Some(id) = calendar {
        if let Err(error) = remove_events(id).await {
            warnings.push(format!(
                "Brief's events are still in the Brief calendar ({error}); remove them in \
                 Calendar."
            ));
        }
    }
    if let Some(folder) = folder {
        crate::data_folder::remove(Path::new(&folder.path))?;
    }
    state.startup_market.clear()?;
    state.providers.clear_disposable_data(directory).await?;
    let snapshot = state.storage()?.erase(warnings)?;
    *state.statement_draft()? = None;
    *state
        .search
        .lock()
        .map_err(|_| "The search index is unavailable")? = None;
    *state.written()? = Default::default();
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::documents::crypto::DocumentKey;
    use crate::inventory::{known, OnErase};

    fn folder() -> PathBuf {
        std::env::temp_dir().join(format!("brief-erase-{}", uuid::Uuid::new_v4()))
    }

    /// Each table of the database at `path` that holds rows, with how many.
    fn filled_tables(path: &Path) -> Vec<(String, i64)> {
        let connection = rusqlite::Connection::open(path).unwrap();
        let names = connection
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        names
            .into_iter()
            .map(|name| {
                let rows = connection
                    .query_row(&format!("SELECT COUNT(*) FROM \"{name}\""), [], |row| {
                        row.get(0)
                    })
                    .unwrap();
                (name, rows)
            })
            .filter(|(_, rows)| *rows > 0)
            .collect()
    }

    /// The rows an erased finance database holds: the empty state, the log's one erase, and
    /// SQLite's counter of the log's sequence numbers.
    const ERASED_ROWS: [&str; 8] = [
        "state_meta",
        "snapshot_scalar",
        "snapshot_entity",
        "finance_settings",
        "sqlite_sequence",
        "changesets",
        "blobs",
        "log_device",
    ];

    #[tokio::test]
    async fn erase_leaves_only_what_the_inventory_keeps() {
        let root = folder();
        let directory = root.join("data");
        let state = AppState::for_tests(&directory);
        let key = DocumentKey::generate();
        {
            let mut storage = state.storage().unwrap();
            let contents = b"synthetic statement";
            let document: crate::documents::Document = serde_json::from_value(serde_json::json!({
                "id": crate::statements::content_id(contents), "fileName": "Statement.pdf",
                "mediaType": "application/pdf", "size": contents.len(),
                "importedAt": "2026-10-15T12:00:00Z", "kind": "statement",
            }))
            .unwrap();
            let sealed = key.seal(&document.id, contents).unwrap();
            storage
                .add_documents(vec![(document.clone(), sealed)], &key)
                .unwrap();
            storage.open_document_copy(&document.id, &key).unwrap();
            let mut settings = storage.data.settings.clone();
            settings.calendar_id = Some("calendar-synthetic".into());
            storage.save_settings(settings, false).unwrap();
            let statement = crate::database::BankStatement {
                id: "statement-july".into(),
                item_id: "item-synthetic".into(),
                account_id: "plaid:checking".into(),
                account_name: "Synthetic Checking".into(),
                year: 2026,
                month: 7,
                date_posted: None,
                fetched_at: "2026-08-01T12:00:00Z".into(),
                bytes: 0,
            };
            storage
                .save_bank_statement(&statement, &"a".repeat(64), b"%PDF-synthetic")
                .unwrap();
            storage.record_failed_sync("run", "2026-08-01T12:00:00Z", "failed", Default::default());
            // A restore keeps the database it replaced in backups/, beside the day's copy.
            let backup = root.join("backup.sqlite3");
            storage.export_backup(&backup, Some(&key), None).unwrap();
            storage.import_backup(&backup, Some(&key), None).unwrap();
        }
        crate::places::cache::save(
            &directory.join("places.sqlite3"),
            "release-synthetic",
            "search-synthetic",
            &[],
            chrono::Utc::now(),
        )
        .unwrap();
        // What a crash, an earlier build, or a release leaves.
        for name in [
            "finance-state.retained-0000.sqlite3",
            "finance-state.backup.retained-0000.sqlite3",
            "finance-state.backup.sqlite3-journal",
            "finance-state.scratch-0000",
            "finance-state.0000.candidate",
            "finance-state.0000.import",
            "finance-state.0000.tmp",
            "finance-state.json",
            "plaid-cache.json",
            crate::panic_log::FILE,
        ] {
            fs::write(directory.join(name), b"copy").unwrap();
        }
        let release = directory
            .join(crate::storage::generations::RELEASES)
            .join("pre-release-abc1234-20261110-090000");
        fs::create_dir_all(&release).unwrap();
        fs::write(release.join("finance-state.sqlite3"), b"copy").unwrap();

        let mut removed = None;
        let snapshot = erase_everything(&state, &directory, |id| {
            removed = Some(id);
            async { Ok(()) }
        })
        .await
        .unwrap();
        assert_eq!(removed.as_deref(), Some("calendar-synthetic"));
        assert_eq!(snapshot["syncWarnings"], serde_json::json!([]));
        for entry in fs::read_dir(&directory).unwrap().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let on_erase = known(&name).map(|(_, on_erase)| on_erase);
            assert!(
                matches!(on_erase, Some(OnErase::Kept | OnErase::Emptied)),
                "{name} is left, and the inventory says {on_erase:?}"
            );
            if on_erase == Some(OnErase::Emptied) && entry.path().is_file() {
                for (table, rows) in filled_tables(&entry.path()) {
                    assert!(
                        name == crate::storage::generations::LIVE
                            && ERASED_ROWS.contains(&table.as_str()),
                        "{name} still holds {rows} rows in {table}"
                    );
                }
            }
        }
        let storage = state.storage().unwrap();
        assert!(storage.data.documents.is_empty());
        assert!(storage.settings().calendar_id.is_none());
        drop(storage);
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }

    /// Nothing outside Brief's folder that erasing can't reach keeps it from finishing.
    #[tokio::test]
    async fn a_folder_brief_did_not_write_never_blocks_erase() {
        let root = folder();
        let chosen = root.join("chosen");
        let stranger = crate::data_folder::target(&chosen);
        fs::create_dir_all(&stranger).unwrap();
        fs::write(stranger.join("notes.txt"), b"the user's own").unwrap();
        let state = AppState::for_tests(&root.join("data"));
        {
            let mut storage = state.storage().unwrap();
            let mut settings = storage.data.settings.clone();
            settings.calendar_id = Some("calendar-synthetic".into());
            settings.data_folder = Some(crate::settings::DataFolder {
                path: chosen.to_string_lossy().into_owned(),
                masked: false,
            });
            storage.save_settings(settings, false).unwrap();
        }
        // Calendar can't be reached, either.
        let snapshot = erase_everything(&state, &root.join("data"), |_| async {
            Err("Brief doesn't have full access to Calendar".to_owned())
        })
        .await
        .unwrap();
        assert!(stranger.join("notes.txt").exists());
        let warnings = snapshot["syncWarnings"].to_string();
        assert!(
            warnings.contains("still in the Brief calendar"),
            "{warnings}"
        );
        assert!(state.storage().unwrap().settings().data_folder.is_none());
        drop(state);
        fs::remove_dir_all(root).unwrap();
    }
}
