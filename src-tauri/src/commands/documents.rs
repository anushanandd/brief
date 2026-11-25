//! The user's documents: importing files and folders, changing what Brief read, opening an
//! original, and adding a statement's history to an account.
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    documents::{self, crypto, AccountMatch, Document, MAX_DOCUMENT_BYTES},
    files,
    storage::documents::DocumentChange,
    AppState,
};

/// A folder import reads at most this many files, so a wrong pick can't run away.
const MAX_FILES: usize = 2_000;

#[derive(Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(export, rename = "DocumentImport")]
pub(crate) struct ImportSummary {
    /// Ids of the documents added, in the order read.
    added: Vec<String>,
    /// Files already in Brief, by name.
    already: Vec<String>,
    /// Files Brief couldn't keep, with why.
    failed: Vec<Failure>,
    #[ts(type = "import('./FinanceSnapshot').FinanceSnapshot")]
    snapshot: Value,
}

#[derive(Serialize, ts_rs::TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename = "DocumentImportFailure")]
pub(crate) struct Failure {
    name: String,
    reason: String,
}

/// Every file under `paths`, up to `MAX_FILES`, skipping hidden ones, anything that isn't a
/// document, and the readable folder Brief writes, whose exports would come back as documents.
/// Also says whether it stopped at the cap.
fn collect(paths: &[String]) -> (Vec<PathBuf>, bool) {
    let mut found = Vec::new();
    let mut capped = false;
    let mut pending = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    while let Some(path) = pending.pop() {
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if found.len() >= MAX_FILES {
            capped = true;
            break;
        }
        if path.is_dir() {
            if crate::data_folder::ours(&path) {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&path) {
                let mut entries = entries
                    .flatten()
                    .map(|entry| entry.path())
                    .collect::<Vec<_>>();
                entries.sort();
                pending.extend(entries.into_iter().rev());
            }
        } else if path.is_file() {
            found.push(path);
        }
    }
    (found, capped)
}

/// A folder import saves what it read in batches of this many files, or about this many
/// sealed bytes, so a large folder never holds every original in memory at once.
const BATCH_FILES: usize = 25;
const BATCH_BYTES: usize = 32 * 1024 * 1024;

/// What a folder import found: ids added, names already in Brief, and files that failed.
#[derive(Default)]
struct Imported {
    added: Vec<String>,
    already: Vec<String>,
    failed: Vec<Failure>,
}

/// Reads the files under `paths` with `ingest`, seals each with `key`, and hands each batch to
/// `save` before reading on. `known` holds the ids already in Brief. A file that can't be read,
/// or whose reading panics, fails alone.
fn import_folder(
    paths: &[String],
    mut known: std::collections::BTreeSet<String>,
    key: &crypto::DocumentKey,
    ingest: impl Fn(&Path, &str, &[u8]) -> Result<Document, String>,
    progress: impl Fn(usize, usize),
    mut save: impl FnMut(Vec<(Document, Vec<u8>)>) -> Result<(), String>,
) -> Result<Imported, String> {
    let (files, capped) = collect(paths);
    let mut imported = Imported::default();
    let (mut batch, mut bytes) = (Vec::new(), 0);
    let total = files.len();
    for (index, path) in files.iter().enumerate() {
        progress(index, total);
        let name = file_name(path);
        let Ok(contents) = files::read_bounded(path, MAX_DOCUMENT_BYTES) else {
            imported.failed.push(Failure {
                name,
                reason: "Empty, unreadable, or larger than 40 MB".into(),
            });
            continue;
        };
        let id = crate::statements::content_id(&contents);
        if !known.insert(id) {
            imported.already.push(name);
            continue;
        }
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ingest(path, &name, &contents)
        }))
        .unwrap_or_else(|_| Err("Brief stopped reading this file".into()))
        .and_then(|document| Ok((key.seal(&document.id, &contents)?, document)));
        match read {
            Ok((sealed, document)) => {
                bytes += sealed.len();
                imported.added.push(document.id.clone());
                batch.push((document, sealed));
            }
            Err(reason) => imported.failed.push(Failure { name, reason }),
        }
        if batch.len() >= BATCH_FILES || bytes >= BATCH_BYTES {
            save(std::mem::take(&mut batch))?;
            bytes = 0;
        }
    }
    if !batch.is_empty() {
        save(batch)?;
    }
    progress(total, total);
    if capped {
        imported.failed.push(Failure {
            name: "The rest of the folder".into(),
            reason: "Stopped after 2,000 files".into(),
        });
    }
    Ok(imported)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Document".into())
}

/// Reads files and folders into documents. Reading runs off the storage lock and reports
/// progress; each batch's sealed originals and what was read are saved together.
#[tauri::command]
pub(crate) async fn import_documents(
    paths: Vec<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ImportSummary, String> {
    let (known, accounts) = {
        let storage = state.storage()?;
        storage.ensure_writable()?;
        let data = &storage.data;
        (
            data.documents
                .iter()
                .map(|document| document.id.clone())
                .chain(data.statements.iter().map(|file| file.id.clone()))
                .collect::<std::collections::BTreeSet<_>>(),
            data.snapshot
                .accounts
                .iter()
                .map(|account| (account.id.clone(), account.mask.clone()))
                .collect::<Vec<_>>(),
        )
    };
    let worker = app.clone();
    let imported = tauri::async_runtime::spawn_blocking(move || {
        let key = crypto::keychain_key(true)?.ok_or("Could not create the document key")?;
        let matches = accounts
            .iter()
            .map(|(id, mask)| AccountMatch {
                id,
                mask: mask.as_deref(),
            })
            .collect::<Vec<_>>();
        let now = chrono::Utc::now().to_rfc3339();
        let state = worker.state::<AppState>();
        import_folder(
            &paths,
            known,
            &key,
            |path, name, contents| documents::ingest(path, name, contents, &matches, &now),
            |done, total| {
                let _ = worker.emit(
                    "documents-progress",
                    json!({ "done": done, "total": total }),
                );
            },
            |batch| {
                let _refresh = state.refresh.blocking_lock();
                state.storage()?.add_documents(batch, &key)
            },
        )
    })
    .await
    .map_err(|_| "Reading the documents stopped unexpectedly")??;
    let snapshot = state.storage()?.snapshot()?;
    crate::document_summaries::start(app);
    Ok(ImportSummary {
        added: imported.added,
        already: imported.already,
        failed: imported.failed,
        snapshot,
    })
}

#[tauri::command]
pub(crate) async fn update_document(
    id: String,
    change: DocumentChange,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let _refresh = state.refresh.lock().await;
    state.storage()?.update_document(&id, change)
}

#[tauri::command]
pub(crate) async fn delete_documents(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let _refresh = state.refresh.lock().await;
    state.storage()?.delete_documents(&ids)
}

fn this_macs_key() -> Result<crypto::DocumentKey, String> {
    crypto::keychain_key(false)?.ok_or_else(|| "This Mac has no document key yet".into())
}

/// Opens a document's original in the Mac's own viewer, from a private copy.
#[tauri::command]
pub(crate) async fn open_document(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let key = tauri::async_runtime::spawn_blocking(this_macs_key)
        .await
        .map_err(|_| "Could not read the document key")??;
    let path = state.storage()?.open_document_copy(&id, &key)?;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| "Could not open the document".to_string())
}

/// A document's original, decrypted in memory for Brief's own viewer. Nothing is written to
/// disk.
#[tauri::command]
pub(crate) async fn document_file(
    id: String,
    state: State<'_, AppState>,
) -> Result<tauri::ipc::Response, String> {
    let key = tauri::async_runtime::spawn_blocking(this_macs_key)
        .await
        .map_err(|_| "Could not read the document key")??;
    let contents = state.storage()?.document_contents(&id, &key)?;
    Ok(tauri::ipc::Response::new(contents))
}

/// Reads a document again, as a newer Brief reads it, keeping every value the user typed.
#[tauri::command]
pub(crate) async fn reread_document(
    id: String,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let key = tauri::async_runtime::spawn_blocking(this_macs_key)
        .await
        .map_err(|_| "Could not read the document key")??;
    let (document, contents, accounts) = {
        let storage = state.storage()?;
        let document = storage
            .data
            .documents
            .iter()
            .find(|document| document.id == id)
            .cloned()
            .ok_or("That document was removed")?;
        let contents = storage.document_contents(&id, &key)?;
        let accounts = storage
            .data
            .snapshot
            .accounts
            .iter()
            .map(|account| (account.id.clone(), account.mask.clone()))
            .collect::<Vec<_>>();
        (document, contents, accounts)
    };
    let read: Document = tauri::async_runtime::spawn_blocking(move || {
        // Vision and PDFKit read from a path, so the original is written to a private scratch
        // file that is removed at once.
        let scratch = std::env::temp_dir().join(format!("brief-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&scratch).map_err(|_| "Could not prepare the document")?;
        let path = scratch.join(files::safe_name(&document.file_name));
        files::write_private(&path, &contents, "Could not prepare the document")?;
        let matches = accounts
            .iter()
            .map(|(id, mask)| AccountMatch {
                id,
                mask: mask.as_deref(),
            })
            .collect::<Vec<_>>();
        let read = documents::ingest(
            &path,
            &document.file_name,
            &contents,
            &matches,
            &document.imported_at,
        );
        let _ = std::fs::remove_dir_all(&scratch);
        read
    })
    .await
    .map_err(|_| "Reading the document stopped unexpectedly")??;
    let _refresh = state.refresh.lock().await;
    state.storage()?.replace_reading(read)
}

/// Adds the history in statement documents to one account.
#[tauri::command]
pub(crate) async fn add_document_history(
    ids: Vec<String>,
    account_id: String,
    state: State<'_, AppState>,
) -> Result<Value, String> {
    let key = tauri::async_runtime::spawn_blocking(this_macs_key)
        .await
        .map_err(|_| "Could not read the document key")??;
    let _refresh = state.refresh.lock().await;
    state
        .storage()?
        .add_document_history(&ids, &account_id, &key)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// A folder of `count` distinct activity exports.
    fn exports(count: usize) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("brief-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        for index in 0..count {
            fs::write(
                folder.join(format!("export-{index:04}.csv")),
                format!("Date,Description,Amount\n08/03/2026,Example {index},-10.00\n"),
            )
            .unwrap();
        }
        folder
    }

    fn read(path: &Path, name: &str, contents: &[u8]) -> Result<Document, String> {
        documents::ingest(path, name, contents, &[], "2026-10-15T12:00:00Z")
    }

    fn paths(folder: &Path) -> Vec<String> {
        vec![folder.to_string_lossy().into_owned()]
    }

    #[test]
    fn a_large_folder_is_saved_in_batches() {
        let folder = exports(60);
        let store = folder.with_extension("store");
        let mut storage = crate::storage::Storage::new(store.clone()).unwrap();
        let key = crypto::DocumentKey::generate();
        let mut batches = Vec::new();
        let imported = import_folder(
            &paths(&folder),
            Default::default(),
            &key,
            read,
            |_, _| {},
            |batch| {
                batches.push(batch.len());
                storage.add_documents(batch, &key)
            },
        )
        .unwrap();
        assert_eq!(batches, [25, 25, 10]);
        assert_eq!(imported.added.len(), 60);
        assert!(imported.failed.is_empty());
        assert_eq!(storage.data.documents.len(), 60);
        drop(storage);
        fs::remove_dir_all(folder).unwrap();
        fs::remove_dir_all(store).unwrap();
    }

    #[test]
    fn one_unreadable_file_fails_alone() {
        let folder = exports(3);
        fs::write(folder.join("empty.csv"), b"").unwrap();
        let key = crypto::DocumentKey::generate();
        let mut saved = Vec::new();
        let imported = import_folder(
            &paths(&folder),
            Default::default(),
            &key,
            |path, name, contents| {
                if name == "export-0001.csv" {
                    panic!("a reader failed on this file");
                }
                read(path, name, contents)
            },
            |_, _| {},
            |batch| {
                saved.extend(batch.into_iter().map(|(document, _)| document.file_name));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(saved, ["export-0000.csv", "export-0002.csv"]);
        let mut failed = imported
            .failed
            .iter()
            .map(|failure| failure.name.as_str())
            .collect::<Vec<_>>();
        failed.sort();
        assert_eq!(failed, ["empty.csv", "export-0001.csv"]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_import_says_when_it_stopped_at_the_file_cap() {
        let folder = std::env::temp_dir().join(format!("brief-import-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        // Empty files are counted and fail alone, so nothing is read or sealed.
        for index in 0..=MAX_FILES {
            fs::write(folder.join(format!("{index:04}.csv")), b"").unwrap();
        }
        let imported = import_folder(
            &paths(&folder),
            Default::default(),
            &crypto::DocumentKey::generate(),
            read,
            |_, _| {},
            |_| Ok(()),
        )
        .unwrap();
        assert_eq!(imported.failed.len(), MAX_FILES + 1);
        assert_eq!(
            imported
                .failed
                .last()
                .map(|failure| failure.reason.as_str()),
            Some("Stopped after 2,000 files")
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
