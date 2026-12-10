use std::fs;

use super::*;
use crate::documents::{crypto::DocumentKey, Document, Field, Kind};
use crate::storage::documents::DocumentChange;

fn document(contents: &[u8]) -> Document {
    Document {
        id: crate::statements::content_id(contents),
        file_name: "W-2 2025 Example.jpeg".into(),
        media_type: "image/jpeg".into(),
        size: contents.len() as u64,
        imported_at: "2026-10-15T12:00:00Z".into(),
        kind: Kind::TaxForm,
        form: Some("W-2".into()),
        corrected: false,
        issuer: Some("Example".into()),
        tax_year: Some(2025),
        date: None,
        period_start: None,
        period_end: None,
        account_id: None,
        mask: None,
        fields: vec![Field {
            key: "box1".into(),
            label: "Wages".into(),
            amount: Some(1_000.0),
            ..Field::default()
        }],
        deposits: Vec::new(),
        checks: Vec::new(),
        statement_rows: None,
        statement_csv: None,
        statement_file_id: None,
        reviewed: false,
        person: None,
        unreadable: None,
        reader: 0,
        summary: None,
    }
}

#[test]
fn documents_are_sealed_kept_with_edits_and_removed_with_their_originals() {
    let root = directory();
    let mut storage = Storage::new(root.clone()).unwrap();
    let key = DocumentKey::generate();
    let contents = b"synthetic image".to_vec();
    let saved = document(&contents);
    let id = saved.id.clone();
    storage
        .add_documents(
            vec![(saved.clone(), key.seal(&id, &contents).unwrap())],
            &key,
        )
        .unwrap();
    // The original is kept sealed, and opens only with this key.
    assert_eq!(storage.document_contents(&id, &key).unwrap(), contents);
    assert!(storage
        .document_contents(&id, &DocumentKey::generate())
        .is_err());
    assert!(!fs::read(storage.documents_path().unwrap())
        .unwrap()
        .windows(contents.len())
        .any(|window| window == contents));

    storage
        .update_document(
            &id,
            DocumentChange {
                reviewed: Some(true),
                field: Some(Field {
                    key: "box1".into(),
                    label: "Wages".into(),
                    amount: Some(1_200.0),
                    edited: true,
                    ..Field::default()
                }),
                ..DocumentChange::default()
            },
        )
        .unwrap();
    // A new reading keeps what the user typed.
    storage.replace_reading(saved).unwrap();
    let kept = &storage.data.documents[0];
    assert_eq!(kept.amount("box1"), Some(1_200.0));
    assert!(kept.reviewed);
    drop(storage);
    let mut storage = Storage::new(root.clone()).unwrap();
    assert_eq!(storage.data.documents.len(), 1);

    storage.delete_documents(std::slice::from_ref(&id)).unwrap();
    assert!(storage.data.documents.is_empty());
    assert!(storage.document_contents(&id, &key).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn two_documents_imported_on_different_days_reopen_without_replay() {
    let root = directory();
    let mut storage = Storage::new(root.clone()).unwrap();
    let key = DocumentKey::generate();
    let (mut earlier, mut later) = (document(b"synthetic one"), document(b"synthetic two"));
    // The one imported later sorts first by id.
    if earlier.id < later.id {
        std::mem::swap(&mut earlier, &mut later);
    }
    earlier.imported_at = "2026-10-14T12:00:00Z".into();
    later.imported_at = "2026-10-15T12:00:00Z".into();
    for (document, contents) in [(earlier, b"synthetic one"), (later, b"synthetic two")] {
        let sealed = key.seal(&document.id, contents).unwrap();
        storage
            .add_documents(vec![(document, sealed)], &key)
            .unwrap();
    }
    let path = storage.database_path().to_owned();
    drop(storage);
    let (_, tables) = change::authoritative(&Database::open(&path).unwrap()).unwrap();
    assert_eq!(tables, change::Tables::Current);
    let check = change::check(
        &Database::open_read_only(&path).unwrap(),
        chrono::Utc::now(),
    );
    assert_eq!(
        check.outcome,
        change::Outcome::Matches,
        "{:?}",
        check.detail
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn documents_a_checkpoint_holds_out_of_import_order_reopen_without_replay() {
    let root = directory();
    let mut storage = Storage::new(root.clone()).unwrap();
    let (mut earlier, later) = (document(b"synthetic one"), document(b"synthetic two"));
    earlier.imported_at = "2026-10-14T12:00:00Z".into();
    // A log begun by an older build holds documents in its order, here newest first.
    storage.data.documents = vec![later, earlier];
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    let path = storage.database_path().to_owned();
    drop(storage);
    let (_, tables) = change::authoritative(&Database::open(&path).unwrap()).unwrap();
    assert_eq!(tables, change::Tables::Current);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn reading_a_statement_in_history_again_replaces_only_its_descriptions() {
    let directory = directory();
    let mut storage = super::statements::storage_with_plaid_cash(&directory);
    let csv = |grocer: &str, amount: &str| {
        format!(
            "Date,Description,Amount\n08/20/2026,\"PAYROLL EXAMPLE\",250.00\n\
             08/03/2026,\"{grocer}\",{amount}\n"
        )
    };
    let polluted = csv("GROCER Page of August 2026 Account Number:", "-31.25");
    let (_, draft) = storage
        .preview_statement("statement.pdf".into(), polluted.clone().into_bytes())
        .unwrap();
    storage.import_statement(draft, "plaid:cash", None).unwrap();
    let old_file = storage.data.statements[0].id.clone();
    let mut saved = Document {
        kind: Kind::Statement,
        statement_csv: Some(polluted),
        statement_file_id: Some(old_file.clone()),
        ..document(b"synthetic statement")
    };
    storage
        .add_documents(
            vec![(
                saved.clone(),
                DocumentKey::generate().seal(&saved.id, b"x").unwrap(),
            )],
            &DocumentKey::generate(),
        )
        .unwrap();
    let grocer = |storage: &Storage| {
        storage.snapshot().unwrap()["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["amount"] == -31.25)
            .map(|row| row["description"].as_str().unwrap().to_owned())
    };

    // A reading whose figures differ leaves the history alone.
    saved.statement_csv = Some(csv("GROCER", "-31.00"));
    storage.replace_reading(saved.clone()).unwrap();
    assert_eq!(storage.data.statements[0].id, old_file);

    saved.statement_csv = Some(csv("GROCER", "-31.25"));
    storage.replace_reading(saved).unwrap();
    assert_eq!(storage.data.statements.len(), 1);
    let new_file = storage.data.statements[0].id.clone();
    assert_ne!(new_file, old_file);
    assert_eq!(
        storage.data.documents[0].statement_file_id.as_deref(),
        Some(new_file.as_str())
    );
    assert_eq!(grocer(&storage).as_deref(), Some("GROCER"));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_backup_carries_documents_and_opens_them_on_another_mac_with_its_passphrase() {
    let root = directory();
    let mut storage = Storage::new(root.join("this")).unwrap();
    let here = DocumentKey::generate();
    let contents = b"synthetic pay statement".to_vec();
    let saved = document(&contents);
    let id = saved.id.clone();
    storage
        .add_documents(vec![(saved, here.seal(&id, &contents).unwrap())], &here)
        .unwrap();
    let portable = root.join("portable.sqlite3");
    storage
        .export_backup(&portable, Some(&here), Some("correct horse"))
        .unwrap();
    let local = root.join("local.sqlite3");
    storage.export_backup(&local, Some(&here), None).unwrap();

    let there = DocumentKey::generate();
    let mut other = Storage::new(root.join("other")).unwrap();
    assert_eq!(
        other
            .inspect_backup(&portable, Some(&there))
            .unwrap()
            .document_key,
        "passphrase"
    );
    assert_eq!(
        other
            .inspect_backup(&local, Some(&there))
            .unwrap()
            .document_key,
        "otherMac"
    );
    assert_eq!(
        storage
            .inspect_backup(&local, Some(&here))
            .unwrap()
            .document_key,
        "thisMac"
    );
    // A wrong passphrase changes nothing.
    assert!(other
        .import_backup(&portable, Some(&there), Some("wrong"))
        .is_err());
    assert!(other.data.documents.is_empty());

    other
        .import_backup(&portable, Some(&there), Some("correct horse"))
        .unwrap();
    assert_eq!(other.document_contents(&id, &there).unwrap(), contents);

    // Without a passphrase, what Brief read comes back but the original stays locked.
    let mut third = Storage::new(root.join("third")).unwrap();
    third.import_backup(&local, Some(&there), None).unwrap();
    assert_eq!(third.data.documents.len(), 1);
    assert!(third.document_contents(&id, &there).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_field_change_leaves_other_fields_edits() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let key = DocumentKey::generate();
    let contents = b"synthetic form".to_vec();
    let mut saved = document(&contents);
    saved.fields.push(Field {
        key: "box2".into(),
        label: "Federal tax withheld".into(),
        amount: Some(100.0),
        ..Field::default()
    });
    let id = saved.id.clone();
    let original = saved.fields.clone();
    storage
        .add_documents(vec![(saved, key.seal(&id, &contents).unwrap())], &key)
        .unwrap();
    // Two quick edits, each made from the fields as they were before either.
    for (index, amount) in [(0, 1_200.0), (1, 120.0)] {
        storage
            .update_document(
                &id,
                DocumentChange {
                    field: Some(Field {
                        amount: Some(amount),
                        edited: true,
                        ..original[index].clone()
                    }),
                    ..DocumentChange::default()
                },
            )
            .unwrap();
    }
    let kept = &storage.data.documents[0];
    assert_eq!(kept.amount("box1"), Some(1_200.0));
    assert_eq!(kept.amount("box2"), Some(120.0));
    assert_eq!(kept.fields.len(), 2);
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_reread_keeps_a_kind_and_year_set_by_hand() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let key = DocumentKey::generate();
    let contents = b"synthetic form".to_vec();
    let read = document(&contents);
    let id = read.id.clone();
    let unread = Document {
        tax_year: None,
        issuer: None,
        ..read.clone()
    };
    storage
        .add_documents(vec![(unread, key.seal(&id, &contents).unwrap())], &key)
        .unwrap();
    storage
        .update_document(
            &id,
            DocumentChange {
                kind: Some(Kind::TaxReturn),
                form: Some("1040".into()),
                ..DocumentChange::default()
            },
        )
        .unwrap();
    storage.replace_reading(read.clone()).unwrap();
    let kept = &storage.data.documents[0];
    assert_eq!(kept.kind, Kind::TaxReturn);
    assert_eq!(kept.form.as_deref(), Some("1040"));
    // What was never set comes from the new reading.
    assert_eq!(kept.tax_year, Some(2025));
    assert_eq!(kept.issuer.as_deref(), Some("Example"));

    storage
        .update_document(
            &id,
            DocumentChange {
                tax_year: Some(2024),
                ..DocumentChange::default()
            },
        )
        .unwrap();
    storage.replace_reading(read).unwrap();
    assert_eq!(storage.data.documents[0].tax_year, Some(2024));
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn an_opened_copy_takes_its_types_extension() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let key = DocumentKey::generate();
    let contents = b"%PDF-synthetic".to_vec();
    let saved = Document {
        file_name: "Statement.html".into(),
        media_type: "application/pdf".into(),
        ..document(&contents)
    };
    let id = saved.id.clone();
    storage
        .add_documents(vec![(saved, key.seal(&id, &contents).unwrap())], &key)
        .unwrap();
    let opened = storage.open_document_copy(&id, &key).unwrap();
    assert_eq!(
        opened.file_name().unwrap().to_string_lossy(),
        "Statement.pdf"
    );
    assert_eq!(fs::read(opened).unwrap(), contents);
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

fn tables(path: &std::path::Path) -> Vec<String> {
    let connection = rusqlite::Connection::open(path).unwrap();
    let mut statement = connection
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .unwrap();
    let names = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
}

#[test]
fn a_database_restored_by_an_older_build_is_cleaned_at_launch_and_keeps_locked_originals() {
    use crate::documents::files::DocumentFiles;

    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let (here, elsewhere) = (DocumentKey::generate(), DocumentKey::generate());
    let (kept, locked) = (document(b"synthetic one"), document(b"synthetic two"));
    storage
        .add_documents(
            vec![(kept.clone(), here.seal(&kept.id, b"synthetic one").unwrap())],
            &here,
        )
        .unwrap();
    let finance = storage.database_path().to_owned();
    drop(storage);
    // An older build's restore left the backup's originals and key in the finance database.
    let left = DocumentFiles::open(&finance).unwrap();
    left.put(&kept.id, &elsewhere.fingerprint(), b"stale")
        .unwrap();
    let sealed = elsewhere.seal(&locked.id, b"synthetic two").unwrap();
    left.put(&locked.id, &elsewhere.fingerprint(), &sealed)
        .unwrap();
    drop(left);
    DocumentFiles::write_backup_key(&finance, &elsewhere.fingerprint(), None).unwrap();

    let storage = Storage::new(directory.clone()).unwrap();
    let names = tables(&finance);
    assert!(!names.contains(&"document_files".to_owned()), "{names:?}");
    assert!(!names.contains(&"document_key".to_owned()), "{names:?}");
    // The original this Mac opens stays as it was; the locked one is kept as it is.
    assert_eq!(
        storage.document_contents(&kept.id, &here).unwrap(),
        b"synthetic one"
    );
    let originals = DocumentFiles::open(&storage.documents_path().unwrap()).unwrap();
    assert_eq!(
        originals.get(&locked.id).unwrap(),
        Some((sealed, elsewhere.fingerprint()))
    );
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_restore_leaves_no_document_tables_in_the_finance_database() {
    let root = directory();
    let mut storage = Storage::new(root.join("store")).unwrap();
    let key = DocumentKey::generate();
    let contents = b"synthetic pay statement".to_vec();
    let saved = document(&contents);
    let id = saved.id.clone();
    storage
        .add_documents(vec![(saved, key.seal(&id, &contents).unwrap())], &key)
        .unwrap();
    let backup = root.join("backup.sqlite3");
    storage
        .export_backup(&backup, Some(&key), Some("correct horse"))
        .unwrap();
    assert!(tables(&backup).contains(&"document_files".to_owned()));

    storage.import_backup(&backup, Some(&key), None).unwrap();
    let live = tables(storage.database_path());
    assert!(!live.contains(&"document_files".to_owned()), "{live:?}");
    assert!(!live.contains(&"document_key".to_owned()), "{live:?}");
    assert_eq!(storage.document_contents(&id, &key).unwrap(), contents);

    // A document deleted after the restore is gone from the next backup too.
    storage.delete_documents(std::slice::from_ref(&id)).unwrap();
    let next = root.join("next.sqlite3");
    storage.export_backup(&next, Some(&key), None).unwrap();
    let carried = rusqlite::Connection::open(&next)
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'document_files'",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(carried, 0);
    drop(storage);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn originals_are_restored_one_at_a_time() {
    let root = directory();
    let mut storage = Storage::new(root.join("store")).unwrap();
    let (here, elsewhere) = (DocumentKey::generate(), DocumentKey::generate());
    let originals = [&b"synthetic one"[..], b"synthetic two", b"synthetic three"];
    let documents = originals.map(document);
    storage
        .add_documents(
            documents
                .iter()
                .zip(originals)
                .take(2)
                .map(|(document, contents)| {
                    (document.clone(), here.seal(&document.id, contents).unwrap())
                })
                .collect(),
            &here,
        )
        .unwrap();
    // The third was sealed by another Mac whose key the backup doesn't carry.
    let locked = &documents[2];
    storage
        .add_documents(
            vec![(
                locked.clone(),
                elsewhere.seal(&locked.id, originals[2]).unwrap(),
            )],
            &elsewhere,
        )
        .unwrap();
    let backup = root.join("backup.sqlite3");
    storage.export_backup(&backup, Some(&here), None).unwrap();

    let mut other = Storage::new(root.join("other")).unwrap();
    assert_eq!(other.import_backup(&backup, Some(&here), None).unwrap(), 1);
    for (document, contents) in documents.iter().zip(originals).take(2) {
        assert_eq!(
            other.document_contents(&document.id, &here).unwrap(),
            contents
        );
    }
    // The locked original is kept as it is, for the Mac whose key opens it.
    assert_eq!(
        other.document_contents(&locked.id, &elsewhere).unwrap(),
        originals[2]
    );
    drop((storage, other));
    fs::remove_dir_all(root).unwrap();
}
