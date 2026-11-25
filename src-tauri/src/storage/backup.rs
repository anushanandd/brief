//! Backups, restore, and recovery. Every durable change backs the database up first through
//! SQLite's Backup API; a database that cannot be read opens read-only beside its retained copy.
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use serde_json::Value;

use super::{
    change::Reason, empty_state, validate_state, BackupInfo, FinanceState, Storage,
    EDIT_BACKUP_INTERVAL,
};
use crate::database::Database;
use crate::documents::{crypto::DocumentKey, files::DocumentFiles};

/// A file that is removed when dropped unless kept, so a failed step leaves nothing behind.
pub(super) struct Scratch {
    path: PathBuf,
    kept: bool,
}

impl Scratch {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path, kept: false }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.kept {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl Storage {
    pub(super) fn backup_path(&self) -> PathBuf {
        self.path.with_file_name(super::generations::ROLLING)
    }

    fn data_directory(&self) -> Result<&Path, String> {
        self.path
            .parent()
            .ok_or_else(|| "Local data directory unavailable".into())
    }

    /// Backs the database up before a durable write: the rolling copy every time, and the
    /// day's dated copy in `backups/` on the day's first write.
    pub(super) fn back_up(&self) -> Result<(), String> {
        // While recovering, the open database is an empty stand-in, not the user's data; the
        // originals are retained instead, and a copy of it would replace the rolling backup.
        if self.recovery.is_some() {
            return Ok(());
        }
        self.database.backup(&self.backup_path())?;
        super::generations::keep_daily(&self.database, self.data_directory()?, (self.today)())
    }

    pub fn recover(&mut self, restore: bool) -> Result<Value, String> {
        let recovery = self.recovery.as_ref().ok_or("No recovery is needed")?;
        if restore && !recovery.can_restore {
            return Err("No valid retained snapshot is available".into());
        }
        let source = self.recovery_source.clone().filter(|_| restore);
        let next = validate_state(if restore {
            self.data.clone()
        } else {
            empty_state()?
        })?;
        // Retain the original bytes before replacing anything, including a newer-version file;
        // a restore retains the database itself as it installs the copy.
        let originals = match source {
            Some(_) => vec![self.backup_path()],
            None => vec![self.path.clone(), self.backup_path()],
        };
        for path in &originals {
            if path.exists() {
                super::generations::retain(self.data_directory()?, |retained| {
                    fs::copy(path, retained).map(drop).map_err(|_| {
                        "Could not retain the original file; no recovery was applied".into()
                    })
                })?;
            }
        }
        if let Some(source) = source {
            // The chosen copy whole: its log, statements, sessions, and summaries.
            self.import_backup(&source, None, None)?;
        } else {
            // Only an earlier version's JSON, or a fresh start: a database holding the state.
            let temporary = super::generations::scratch(self.data_directory()?);
            let mut database = Database::open(temporary.path())?;
            database.checkpoint(
                &next,
                if restore {
                    Reason::Restore
                } else {
                    Reason::Start
                },
            )?;
            drop(database);
            fs::rename(temporary.path(), &self.path).map_err(|error| error.to_string())?;
            self.database = Database::open(&self.path)?;
            self.data = next;
            self.recovery = None;
            self.pending = None;
        }
        self.recovery_source = None;
        // Primary is now valid. A failed backup is safe to retry on the next durable write.
        let _ = self.back_up();
        self.snapshot()
    }

    /// Erases every copy of the user's finance data Brief keeps in its folder: each file
    /// `inventory::KNOWN` says erasing removes, and the finance database's rows. Documents'
    /// originals go too; this Mac's document key stays in Keychain, so backups saved earlier
    /// still open, as do other Keychain credentials. `warnings` say what erasing couldn't reach,
    /// and stay in the erased snapshot until the next refresh.
    pub fn erase(&mut self, warnings: Vec<String>) -> Result<Value, String> {
        self.ensure_writable()?;
        let directory = self.data_directory()?;
        for entry in fs::read_dir(directory)
            .map_err(|_| "Brief's data folder can't be read")?
            .flatten()
        {
            let removed = crate::inventory::known(&entry.file_name().to_string_lossy())
                .is_some_and(|(_, on_erase)| on_erase == crate::inventory::OnErase::Removed);
            if removed && entry.path().is_file() {
                fs::remove_file(entry.path())
                    .map_err(|_| "Could not remove retained financial data")?;
            }
        }
        // The copies in backups/ and releases/.
        super::generations::erase(directory)?;
        let opened = self.opened_directory()?;
        if opened.exists() {
            fs::remove_dir_all(opened).map_err(|_| "Could not remove opened statements")?;
        }

        let mut next = empty_state()?;
        next.snapshot.sync_warnings = warnings;
        next.revision = self
            .data
            .revision
            .checked_add(1)
            .ok_or("Snapshot revision overflow")?;
        next.snapshot.revision = Some(next.revision);
        next.snapshot.updated_at = chrono::Utc::now().to_rfc3339();
        self.database.erase(&next)?;
        self.data = next;
        self.pending = None;
        self.recovery = None;
        self.snapshot()
    }

    /// Retains the pre-edit database before a small edit. Snapshot commits, restores, and
    /// erasure always back up first; consecutive small edits at one revision reuse a recent copy.
    pub(super) fn backup_before_edit(&mut self) -> Result<(), String> {
        let revision = self.data.revision;
        if self
            .edit_backup
            .is_some_and(|(at, saved)| saved == revision && at.elapsed() < EDIT_BACKUP_INTERVAL)
        {
            return Ok(());
        }
        self.back_up()?;
        self.edit_backup = Some((Instant::now(), revision));
        Ok(())
    }

    /// Writes a backup. Documents' originals go in still sealed, with this Mac's key named
    /// and, when the user gives a passphrase, sealed under it so another Mac can open them.
    pub fn export_backup(
        &self,
        destination: &Path,
        key: Option<&DocumentKey>,
        passphrase: Option<&str>,
    ) -> Result<(), String> {
        // A new file only: a mistaken selection cannot overwrite a database or any user file.
        drop(crate::files::create_private(destination)?);
        let written = Scratch::new(destination.to_owned());
        self.database.backup(destination)?;
        if let Some(key) = key.filter(|_| !self.data.documents.is_empty()) {
            if self.documents_path()?.exists() {
                DocumentFiles::open(&self.documents_path()?)?.copy_into(destination)?;
            }
            let wrapped = passphrase
                .map(|passphrase| key.wrap(passphrase))
                .transpose()?;
            DocumentFiles::write_backup_key(destination, &key.fingerprint(), wrapped.as_deref())?;
        }
        Database::validate_backup(destination)?;
        written.keep();
        Ok(())
    }

    pub fn inspect_backup(
        &self,
        source: &Path,
        key: Option<&DocumentKey>,
    ) -> Result<BackupInfo, String> {
        let (temporary, database, state) = self.validated_backup_copy(source)?;
        drop(database);
        let document_key = match DocumentFiles::read_backup_key(temporary.path())? {
            None => "none",
            Some((fingerprint, _)) if key.is_some_and(|key| key.fingerprint() == fingerprint) => {
                "thisMac"
            }
            Some((_, Some(_))) => "passphrase",
            Some((_, None)) => "otherMac",
        };
        Ok(BackupInfo {
            updated_at: state.snapshot.updated_at,
            revision: state.revision,
            schema_version: state.schema_version,
            accounts: state.snapshot.accounts.len(),
            transactions: state.snapshot.transactions.len(),
            holdings: state.snapshot.holdings.len(),
            documents: state.documents.len(),
            document_key,
        })
    }

    /// Puts the document originals the database at `copy` carries into `documents.sqlite3`, one
    /// at a time: as they are when this Mac sealed them, opened with `theirs` (the backup's key)
    /// and sealed again with this Mac's when it can, and otherwise as they are, unless a copy is
    /// already here, for the Mac whose key opens them. Returns how many this Mac can't open.
    fn restore_document_files(
        &self,
        copy: &Path,
        key: Option<&DocumentKey>,
        theirs: Option<&DocumentKey>,
    ) -> Result<usize, String> {
        let here = key.map(DocumentKey::fingerprint);
        let mut store = None;
        let mut locked = 0;
        DocumentFiles::each_in(copy, |id, fingerprint, sealed| {
            let store = match &mut store {
                Some(store) => store,
                empty => empty.insert(DocumentFiles::open(&self.documents_path()?)?),
            };
            let opened = theirs
                .filter(|theirs| theirs.fingerprint() == fingerprint)
                .and_then(|theirs| theirs.open(&id, &sealed).ok());
            match (key, opened) {
                _ if here.as_ref() == Some(&fingerprint) => store.put(&id, &fingerprint, &sealed),
                (Some(key), Some(contents)) => {
                    store.put(&id, &key.fingerprint(), &key.seal(&id, &contents)?)
                }
                _ => {
                    locked += 1;
                    store.put_missing(&id, &fingerprint, &sealed)
                }
            }
        })?;
        Ok(locked)
    }

    /// Restores the backup at `source` whole: its state and change log, statements, and saved
    /// sessions and summaries. Its document originals go to `documents.sqlite3` first, never into
    /// the finance database. Returns how many originals this Mac can't open.
    pub fn import_backup(
        &mut self,
        source: &Path,
        key: Option<&DocumentKey>,
        passphrase: Option<&str>,
    ) -> Result<usize, String> {
        // Not a Brief backup, or a wrong passphrase, stops the restore before anything is copied.
        Database::check_brief_file(source)?;
        let theirs = match (DocumentFiles::read_backup_key(source)?, passphrase) {
            (Some((_, Some(wrapped))), Some(passphrase)) => {
                Some(DocumentKey::unwrap(&wrapped, passphrase)?)
            }
            _ => None,
        };
        let (temporary, database, next) = self.validated_backup_copy(source)?;
        // Originals go in before the state is swapped, so no restored document lacks its file.
        let locked = self.restore_document_files(temporary.path(), key, theirs.as_ref())?;
        let installed = self.install_backup(temporary, database, next);
        // A failed install in recovery leaves the shown copy, not the user's documents, so
        // nothing is pruned by it.
        if installed.is_ok() || self.recovery.is_none() {
            self.prune_document_files()?;
        }
        installed.map(|()| locked)
    }

    /// Replaces the finance database with the validated copy `database` holds at `next`.
    fn install_backup(
        &mut self,
        temporary: Scratch,
        mut database: Database,
        mut next: FinanceState,
    ) -> Result<(), String> {
        database.drop_document_tables()?;
        next.revision = self
            .data
            .revision
            .max(next.revision)
            .checked_add(1)
            .ok_or("Revision overflow")?;
        next.snapshot.revision = Some(next.revision);
        // The backup's log comes with it; replay starts from the state as restored.
        database.checkpoint(&next, Reason::Restore)?;
        Database::validate_backup(temporary.path())?;
        super::generations::retain(self.data_directory()?, |retained| {
            if self.recovery.is_some() && self.path.exists() {
                fs::copy(&self.path, retained)
                    .map(drop)
                    .map_err(|_| "Could not retain the unreadable finance database".into())
            } else {
                self.database.backup(retained)
            }
        })?;
        self.back_up()?;
        if self.recovery.is_some() {
            drop(database);
            fs::rename(temporary.path(), &self.path).map_err(|_| "Could not install backup")?;
            self.database = Database::open(&self.path)?;
        } else {
            self.database.restore_from(&database)?;
        }
        self.data = next;
        self.pending = None;
        self.recovery = None;
        Ok(())
    }

    /// A validated copy of the backup at `source`, opened from a scratch file removed with it.
    fn validated_backup_copy(
        &self,
        source: &Path,
    ) -> Result<(Scratch, Database, FinanceState), String> {
        let metadata = fs::metadata(source).map_err(|_| "Backup cannot be read")?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err("Backup is empty or is not a file".into());
        }
        let temporary = super::generations::scratch(self.data_directory()?);
        Database::copy_backup(source, temporary.path())?;
        Database::validate_backup(temporary.path())?;
        let database = Database::open(temporary.path())?;
        // The backup's log is its truth too; the restore checkpoint saves this state whole.
        let (state, _) = super::change::authoritative(&database)?;
        let state = validate_state(state)?;
        Ok((temporary, database, state))
    }
}
