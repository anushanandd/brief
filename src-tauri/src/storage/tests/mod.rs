use super::*;
use crate::finance_contract::edit_json;
use crate::providers::SnapTradeData;

/// A snapshot as JSON, for assertions about what the renderer and the database receive.
fn json(snapshot: &Snapshot) -> Value {
    serde_json::to_value(snapshot).unwrap()
}

#[test]
fn old_history_corrections_are_removed_during_projection_upgrade() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    storage.data.snapshot.updated_at = "2026-09-10T07:30:00Z".into();
    storage.data.snapshot.calculation_version = Some(22);
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    // A key from an older build, which the typed snapshot no longer carries.
    rusqlite::Connection::open(&storage.path)
        .unwrap()
        .execute(
            "INSERT INTO snapshot_scalar(key, value_json) VALUES ('historyCorrections', ?1)",
            [r#"[{"accountId": "snaptrade:brokerage", "date": "2026-09-08", "value": 200}]"#],
        )
        .unwrap();
    storage.data.provider_data.snaptrade = Some(SnapTradeData {
        accounts: vec![serde_json::json!({
            "id": "brokerage", "name": "Brokerage", "institution_name": "Broker",
            "balance": { "total": { "amount": 200, "currency": "USD" } }
        })],
        cash_balances: BTreeMap::from([(
            "brokerage".into(),
            vec![serde_json::json!({
                "currency": { "code": "USD" }, "cash": 200
            })],
        )]),
        positions: BTreeMap::from([("brokerage".into(), vec![])]),
        balance_history: BTreeMap::from([(
            "brokerage".into(),
            vec![
                serde_json::json!({ "date": "2026-09-07", "total_value": 200 }),
                serde_json::json!({ "date": "2026-09-08", "total_value": 9200 }),
            ],
        )]),
        ..SnapTradeData::default()
    });
    assert!(storage.upgrade_projection().unwrap());
    assert_eq!(
        storage
            .data
            .snapshot
            .net_worth_history
            .iter()
            .find(|point| point.date == "2026-09-08")
            .unwrap()
            .value,
        9200.0
    );
    let corrections: i64 = rusqlite::Connection::open(&storage.path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM snapshot_scalar WHERE key = 'historyCorrections'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(corrections, 0);
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn older_calculation_versions_rebuild_from_the_committed_cache() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    storage.data.snapshot.updated_at = "2026-09-10T07:30:00Z".into();
    storage.data.snapshot.calculation_version = Some(4);
    edit_json(&mut storage.data.snapshot, |snapshot| {
        snapshot["benchmarkHistory"] = serde_json::json!([
            { "date": "2026-09-08", "value": 100 },
            { "date": "2026-09-10", "value": 101 }
        ]);
    });
    storage.data.provider_data.snaptrade = Some(SnapTradeData {
        accounts: vec![serde_json::json!({
            "id": "brokerage", "name": "Brokerage", "institution_name": "Broker",
            "balance": { "total": { "amount": 200, "currency": "USD" } }
        })],
        cash_balances: BTreeMap::from([(
            "brokerage".into(),
            vec![serde_json::json!({
                "currency": { "code": "USD" }, "cash": 200
            })],
        )]),
        positions: BTreeMap::from([("brokerage".into(), vec![])]),
        activities: BTreeMap::from([(
            "brokerage".into(),
            vec![serde_json::json!({
                "id": "transfer", "type": "TRANSFER", "amount": 10,
                "trade_date": "2026-09-09T15:30:00Z"
            })],
        )]),
        balance_history: BTreeMap::from([(
            "brokerage".into(),
            vec![serde_json::json!({
                "date": "2026-09-08", "total_value": 190
            })],
        )]),
        history_complete: true,
        activity_complete: true,
        ..SnapTradeData::default()
    });

    assert!(storage.upgrade_projection().unwrap());
    assert_eq!(
        storage.data.snapshot.calculation_version,
        Some(crate::financial_engine::CALCULATION_VERSION)
    );
    let account = &storage.data.snapshot.brokerage_performance[1];
    let today = account.points.last().unwrap();
    assert_eq!(today.net_deposits, Some(200.0));
    assert_eq!(today.sp500, Some(202.0));
    drop(storage);
    assert_eq!(
        Storage::new(directory.clone())
            .unwrap()
            .data
            .snapshot
            .calculation_version,
        Some(crate::financial_engine::CALCULATION_VERSION)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn corrupted_primary_opens_read_only_backup_and_restores_without_discarding_original() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let mut snapshot = json(&storage.data.snapshot);
    snapshot["updatedAt"] = "2026-09-01T12:00:00Z".into();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    storage.commit_value(&id, snapshot.clone()).unwrap();
    // Saved beside the log, so only a copy of the whole database carries them.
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
    storage
        .save_market_sessions(&crate::summary::Closed {
            sessions: vec![sessions::session_record("2026-10-06", 1)],
            events: vec![],
        })
        .unwrap();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            1,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    storage.commit_value(&id, snapshot).unwrap();
    fs::write(&storage.path, b"synthetic corrupt state").unwrap();
    drop(storage);
    let mut storage = Storage::new(directory.clone()).unwrap();
    assert_eq!(storage.data.revision, 1);
    assert_eq!(storage.snapshot().unwrap()["recovery"]["canRestore"], true);
    // Rust's readers, such as Data health, see the same recovery the renderer does.
    assert!(storage.read_view().unwrap().snapshot.recovery.is_some());
    assert!(storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            1,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![]
        )
        .is_err());
    assert!(storage.save_annotations(BTreeMap::new(), true).is_ok());
    assert_eq!(fs::read(&storage.path).unwrap(), b"synthetic corrupt state");
    let kept = Database::open_read_only(&storage.backup_path())
        .unwrap()
        .log_summary()
        .unwrap()
        .changesets;
    let restored = storage.recover(true).unwrap();
    assert!(restored.get("recovery").is_none());
    // The copy's state, at the next revision, as any restore saves it.
    assert_eq!(load_database(&storage.path).unwrap().1.revision, 2);
    // The chosen copy is installed whole: its log, with the restore after it, its bank
    // statements, and its market sessions.
    assert_eq!(storage.log_summary().unwrap().changesets, kept + 1);
    assert_eq!(storage.bank_statement_ids().unwrap().len(), 1);
    let day = |value: &str| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").unwrap();
    assert_eq!(
        storage
            .database
            .market_sessions(day("2026-10-01"), day("2026-10-09"))
            .unwrap()
            .len(),
        1
    );
    assert!(
        fs::read_dir(directory.join(crate::storage::generations::DIRECTORY))
            .unwrap()
            .filter_map(Result::ok)
            .any(
                |entry| entry.file_name().to_string_lossy().contains("retained-")
                    && fs::read(entry.path()).unwrap() == b"synthetic corrupt state"
            )
    );
    drop(storage);
    assert!(Storage::new(directory.clone()).unwrap().recovery.is_none());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn recovery_without_a_valid_backup_requires_an_explicit_fresh_start() {
    let directory = directory();
    let storage = Storage::new(directory.clone()).unwrap();
    fs::write(&storage.path, b"corrupt primary").unwrap();
    fs::write(storage.backup_path(), b"corrupt backup").unwrap();
    drop(storage);
    let mut storage = Storage::new(directory.clone()).unwrap();
    assert!(!storage.recovery.as_ref().unwrap().can_restore);
    assert!(storage.recover(true).is_err());
    assert!(storage.recover(false).is_ok());
    assert_eq!(storage.data.revision, 0);
    assert_eq!(
        fs::read_dir(directory.join(crate::storage::generations::DIRECTORY))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains("retained-"))
            .count(),
        2
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_missing_primary_does_not_overwrite_a_valid_retained_snapshot() {
    let directory = directory();
    let storage = Storage::new(directory.clone()).unwrap();
    fs::remove_file(&storage.path).unwrap();
    drop(storage);
    let storage = Storage::new(directory.clone()).unwrap();
    assert!(storage.recovery.as_ref().unwrap().can_restore);
    assert!(!storage.path.exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn nullable_values_require_an_explicit_incomplete_subtotal() {
    let mut snapshot = empty_state().unwrap().snapshot;
    edit_json(&mut snapshot, |snapshot| {
        snapshot["accounts"] = serde_json::json!([
            {"id": "all", "name": "All", "institution": "Brief", "type": "combined", "value": 100},
            {"id": "cash", "name": "Cash", "institution": "Bank", "type": "cash", "value": 100},
            {"id": "card", "name": "Card", "institution": "Bank", "type": "credit", "value": null}
        ]);
        snapshot["netWorth"] = 100.into();
        snapshot["holdings"] = serde_json::json!([{"ticker": "UNPRICED", "name": "Unpriced", "accountId": "cash", "shares": null, "price": null, "value": null, "costBasis": null, "dailyChangePct": null, "totalChangePct": null, "color": "#000000"}]);
    });
    assert!(validate_snapshot(&snapshot).is_err());
    snapshot.net_worth_incomplete = true;
    assert!(validate_snapshot(&snapshot).is_ok());
}

#[test]
fn confirmed_account_links_are_one_to_one() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    edit_json(&mut storage.data.snapshot, |snapshot| {
        snapshot["accounts"] = serde_json::json!([
            {"id": "all", "name": "All", "institution": "Brief", "type": "combined", "value": 0},
            {"id": "plaid:one", "name": "One", "institution": "Broker", "type": "brokerage", "value": 0},
            {"id": "plaid:two", "name": "Two", "institution": "Broker", "type": "brokerage", "value": 0},
            {"id": "snaptrade:same", "name": "Same", "institution": "Broker", "type": "brokerage", "value": 0}
        ]);
        snapshot["possibleDuplicateAccounts"] = serde_json::json!([
            {"plaidAccountId": "plaid:one", "snaptradeAccountId": "snaptrade:same", "description": "Candidate one"},
            {"plaidAccountId": "plaid:two", "snaptradeAccountId": "snaptrade:same", "description": "Candidate two"}
        ]);
    });
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    storage
        .save_account_link("plaid:one".into(), Some("snaptrade:same".into()))
        .unwrap();
    assert!(storage
        .save_account_link("plaid:two".into(), Some("snaptrade:same".into()))
        .is_err());
    assert_eq!(storage.data.account_links.len(), 1);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failed_validation_retains_original_run_identity_and_committed_state() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let original = json(&storage.data.snapshot);
    let original_disk = json(&storage.database.load().unwrap().unwrap().snapshot);
    let started = "2026-09-18T12:00:00Z";
    storage
        .stage(
            "synthetic-run",
            started,
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    let mut invalid: Snapshot = crate::finance_contract::decode(original.clone()).unwrap();
    invalid.net_worth = 999.0;
    let error = storage.commit("synthetic-run", invalid).unwrap_err();
    assert_eq!(error.code(), "validation_failed");
    storage.fail_pending("synthetic-run", error.code(), &error.to_string());
    assert_eq!(json(&storage.data.snapshot), original);
    assert_eq!(
        json(&storage.database.load().unwrap().unwrap().snapshot),
        original_disk
    );
    let runs = serde_json::to_value(storage.sync_runs().unwrap()).unwrap();
    assert_eq!(runs[0]["id"], "synthetic-run");
    assert_eq!(runs[0]["startedAt"], started);
    assert_eq!(runs[0]["errorCode"], "validation_failed");
    assert_eq!(runs[0]["details"]["phase"], "validation");
    assert_eq!(runs[0]["details"]["reason"], error.to_string());
    assert!(storage.pending.is_none());
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_committed_refresh_keeps_what_each_provider_used_and_each_stage_took() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let snapshot: Snapshot = crate::finance_contract::decode(json(&storage.data.snapshot)).unwrap();
    storage
        .stage(
            "measured-run",
            "2026-09-18T12:00:00Z",
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    let usage = std::collections::BTreeMap::from([(
        "Plaid".to_string(),
        crate::providers::http::Usage {
            requests: 7,
            retries: 1,
            bytes: 4_096,
            duration_ms: Some(1_250),
        },
    )]);
    storage.note_usage("measured-run", usage, 1_400);
    storage.note_usage("another-run", Default::default(), 1);
    storage.note_projection("measured-run", std::time::Duration::from_millis(80));
    assert!(storage.commit("measured-run", snapshot).is_ok());

    let runs = serde_json::to_value(storage.sync_runs().unwrap()).unwrap();
    let details = &runs[0]["details"];
    assert_eq!(runs[0]["outcome"], "committed");
    assert_eq!(
        details["runs"],
        serde_json::json!([
            { "provider": "Plaid", "requests": 7, "retries": 1, "bytes": 4096, "durationMs": 1250 }
        ])
    );
    assert_eq!(details["stages"]["fetchMs"], 1_400);
    assert_eq!(details["stages"]["projectMs"], 80);
    assert!(details["stages"]["commitMs"].is_u64());
    assert!(details["snapshotBytes"].as_u64().unwrap() > 0);
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn explicit_erasure_replaces_finance_state_and_removes_retained_copies() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    storage.data.snapshot.net_worth = 123.0;
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    storage.database.backup(&storage.backup_path()).unwrap();
    let retained = storage.path.with_extension("retained-test.sqlite3");
    fs::write(&retained, b"retained financial data").unwrap();
    // A copy an old migration left behind, with its journal.
    let leftover = storage.path.with_extension("before-migration.sqlite3");
    fs::write(&leftover, b"leftover financial data").unwrap();
    let leftover_wal = storage
        .path
        .with_extension("before-migration.sqlite3-journal");
    fs::write(&leftover_wal, b"leftover journal").unwrap();
    let revision = storage.data.revision;

    let snapshot = storage.erase(Vec::new()).unwrap();

    assert_eq!(snapshot["netWorth"], 0.0);
    assert_eq!(snapshot["revision"], revision + 1);
    assert!(!storage.backup_path().exists());
    assert!(!retained.exists());
    assert!(!leftover.exists());
    assert!(!leftover_wal.exists());
    assert!(storage.path.exists());
    drop(storage);
    assert_eq!(
        Storage::new(directory.clone()).unwrap().snapshot().unwrap()["netWorth"],
        0.0
    );
    fs::remove_dir_all(directory).unwrap();
}

fn directory() -> PathBuf {
    std::env::temp_dir().join(format!("brief-storage-{}", uuid::Uuid::new_v4()))
}

#[test]
fn consecutive_small_edits_share_one_retained_copy_until_the_revision_changes() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let backup_annotations = |storage: &Storage| {
        Database::open(&storage.backup_path())
            .unwrap()
            .load()
            .unwrap()
            .unwrap()
            .annotations
    };
    let edit = |storage: &mut Storage, id: &str| {
        storage
            .save_annotations(
                BTreeMap::from([(
                    id.to_owned(),
                    Annotation {
                        reviewed: Some(true),
                        ..Default::default()
                    },
                )]),
                false,
            )
            .unwrap();
    };
    edit(&mut storage, "first");
    // The copy retained before the first edit predates it.
    assert!(backup_annotations(&storage).is_empty());
    edit(&mut storage, "second");
    assert!(
        backup_annotations(&storage).is_empty(),
        "a recent pre-edit copy is reused"
    );
    // A new revision always retains a fresh copy before the next edit.
    storage.data.revision += 1;
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    edit(&mut storage, "third");
    assert_eq!(backup_annotations(&storage).len(), 2);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn the_renderer_cannot_point_sync_at_another_calendar() {
    use crate::settings::FinanceSettings;
    let mut storage = Storage::new(directory().join("store")).unwrap();
    let pointed = |id: Option<&str>| FinanceSettings {
        calendar_sync: true,
        calendar_id: id.map(str::to_owned),
        ..Default::default()
    };
    storage
        .save_settings(pointed(Some("calendar-other")), false)
        .unwrap();
    assert_eq!(storage.data.settings.calendar_id, None);
    assert!(storage.data.settings.calendar_sync);
    storage.save_calendar_id("calendar-brief".into()).unwrap();
    for importing in [false, true] {
        storage
            .save_settings(pointed(Some("calendar-other")), importing)
            .unwrap();
        assert_eq!(
            storage.data.settings.calendar_id.as_deref(),
            Some("calendar-brief")
        );
    }
    storage.save_settings(pointed(None), false).unwrap();
    assert_eq!(storage.data.settings.calendar_id, None);
}

#[test]
fn settings_and_annotations_persist_apply_at_read_time_and_are_erased() {
    use crate::settings::FinanceSettings;

    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    storage.data.snapshot = serde_json::from_str(include_str!(
        "../../../../src/data/fixtures/native-finance.json"
    ))
    .unwrap();
    // The log holds what Brief reads, so the projected snapshot is saved as a checkpoint.
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    let transaction = storage.data.snapshot.transactions[0].clone();
    let id = transaction.id.clone();

    let saved = storage
        .save_settings(
            FinanceSettings {
                spending_account_id: Some("plaid:card".into()),
                account_names: BTreeMap::from([("plaid:card".into(), " Card ".into())]),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    assert_eq!(saved["settings"]["accountNames"]["plaid:card"], "Card");
    // A legacy import fills only values that are still unset.
    let imported = storage
        .save_settings(
            FinanceSettings {
                spending_account_id: Some("plaid:legacy".into()),
                hidden_benefit_ids: vec!["dining".into()],
                ..Default::default()
            },
            true,
        )
        .unwrap();
    assert_eq!(imported["settings"]["spendingAccountId"], "plaid:card");
    assert_eq!(imported["settings"]["hiddenBenefitIds"][0], "dining");

    let view = |snapshot: &Value| {
        snapshot["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == id.as_str())
            .cloned()
            .unwrap()
    };
    storage
        .save_annotations(
            BTreeMap::from([(
                id.clone(),
                Annotation {
                    category: Some("Manual".into()),
                    reviewed: Some(true),
                    ..Default::default()
                },
            )]),
            false,
        )
        .unwrap();
    let manual = storage.snapshot().unwrap();
    assert_eq!(view(&manual)["category"], "Manual");
    assert_eq!(view(&manual)["categorySource"], "manual");
    assert_eq!(view(&manual)["providerCategory"], transaction.category);
    assert_eq!(view(&manual)["reviewed"], true);

    drop(storage);
    let mut reopened = Storage::new(directory.clone()).unwrap();
    assert_eq!(
        reopened.data.settings.spending_account_id.as_deref(),
        Some("plaid:card")
    );
    let erased = reopened.erase(Vec::new()).unwrap();
    assert!(erased["settings"]["spendingAccountId"].is_null());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn refresh_is_atomic_validated_and_single_use() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let original = json(&storage.data.snapshot);
    let cache: PlaidCache = serde_json::from_value(
        serde_json::json!({"items": {"item": {"cursor": "next", "transactions": []}}}),
    )
    .unwrap();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            cache,
            ProviderDataCache::default(),
            vec!["Offline".into()],
        )
        .unwrap();
    assert_eq!(storage.database.load().unwrap().unwrap().revision, 0);
    assert!(storage
        .commit_value(&id, serde_json::json!({"netWorth": 999}))
        .is_err());
    let mut invalid = original.clone();
    invalid["netWorth"] = 999.into();
    assert!(storage.commit_value(&id, invalid).is_err());
    let result = storage.commit_value(&id, original.clone()).unwrap();
    assert_eq!(result["syncWarnings"][0], "Offline");
    assert_eq!(storage.database.load().unwrap().unwrap().revision, 1);
    assert_eq!(
        serde_json::to_value(&storage.database.load().unwrap().unwrap().plaid_cache).unwrap()
            ["items"]["item"]["cursor"],
        "next"
    );
    assert!(storage.commit_value(&id, original).is_err());
    assert!(storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![]
        )
        .is_err());
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn superseded_refresh_and_unknown_versions_are_rejected() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let old = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    assert!(storage
        .commit_value(&old, storage.data.snapshot.clone())
        .is_err());
    storage.data.schema_version = 2;
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    drop(storage);
    let recovery = Storage::new(directory.clone()).unwrap();
    assert!(recovery.recovery.is_some());
    assert!(recovery.ensure_writable().is_err());
    fs::remove_dir_all(directory).unwrap();
}
#[test]
fn migrates_legacy_data_then_removes_plaintext_sources() {
    let directory = directory();
    fs::create_dir_all(&directory).unwrap();
    let legacy = directory.join("finance-snapshot.json");
    let mut snapshot: Value =
        serde_json::from_str(include_str!("../../../../src/data/empty.json")).unwrap();
    snapshot["accounts"][0]["balanceAsOf"] = "2026-09-05".into();
    snapshot["syncWarnings"] = serde_json::json!(["raw account message"]);
    snapshot["providerStatus"] = serde_json::json!({
        "plaid": {"updatedAt": null, "error": "raw account message"}
    });
    fs::write(&legacy, serde_json::to_vec(&snapshot).unwrap()).unwrap();
    fs::write(directory.join("news.sqlite3"), b"synthetic cache").unwrap();
    let storage = Storage::new(directory.clone()).unwrap();
    snapshot["syncWarnings"] = serde_json::json!([]);
    snapshot["providerStatus"]["plaid"]["error"] = Value::Null;
    let expected: Snapshot = crate::finance_contract::decode(snapshot).unwrap();
    assert_eq!(json(&storage.data.snapshot), json(&expected));
    assert!(!legacy.exists());
    assert!(storage.backup_path().exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&storage.path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(storage.backup_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(directory.join("news.sqlite3"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn inspecting_an_open_primary_uses_a_consistent_sqlite_backup() {
    let directory = directory();
    let storage = Storage::new(directory.clone()).unwrap();
    let info = storage.inspect_backup(&storage.path, None).unwrap();
    assert_eq!(info.revision, storage.data.revision);
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn invalid_legacy_state_opens_recovery_without_creating_a_database() {
    let directory = directory();
    fs::create_dir_all(&directory).unwrap();
    let legacy = directory.join("finance-state.json");
    let mut state = empty_state().unwrap();
    state.snapshot.net_worth = 999.0;
    fs::write(&legacy, serde_json::to_vec(&state).unwrap()).unwrap();

    let storage = Storage::new(directory.clone()).unwrap();

    assert!(storage.recovery.is_some());
    assert!(!storage.path.exists());
    assert!(legacy.exists());
    assert!(storage.ensure_writable().is_err());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn failed_write_preserves_disk_memory_and_pending_refresh() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    let mut invalid = json(&storage.data.snapshot);
    invalid["possibleDuplicateAccounts"] = serde_json::json!([
        {"plaidAccountId": "same", "snaptradeAccountId": "one", "description": "one"},
        {"plaidAccountId": "same", "snaptradeAccountId": "one", "description": "duplicate"}
    ]);
    assert!(storage.commit_value(&id, invalid).is_err());
    assert_eq!(storage.data.revision, 0);
    assert_eq!(storage.database.load().unwrap().unwrap().revision, 0);
    storage
        .commit_value(&id, storage.data.snapshot.clone())
        .unwrap();
    assert_eq!(storage.data.revision, 1);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn annotations_survive_refresh_and_legacy_import_never_overwrites_edits() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    let edits = BTreeMap::from([(
        "transaction".into(),
        Annotation {
            category: Some("Travel".into()),
            reviewed: Some(true),
            benefit_confirmed: Some(true),
            ..Default::default()
        },
    )]);
    storage.save_annotations(edits, false).unwrap();
    let legacy = BTreeMap::from([(
        "transaction".into(),
        Annotation {
            category: Some("Other".into()),
            reviewed: Some(false),
            benefit_confirmed: Some(false),
            ..Default::default()
        },
    )]);
    storage.save_annotations(legacy, true).unwrap();
    storage
        .commit_value(&id, storage.data.snapshot.clone())
        .unwrap();
    drop(storage);
    let restored = Storage::new(directory.clone()).unwrap();
    assert_eq!(
        restored.data.annotations["transaction"].category.as_deref(),
        Some("Travel")
    );
    assert_eq!(
        restored.data.annotations["transaction"].reviewed,
        Some(true)
    );
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn expired_refresh_does_not_commit() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let id = storage
        .stage(
            &uuid::Uuid::new_v4().to_string(),
            &chrono::Utc::now().to_rfc3339(),
            0,
            PlaidCache::default(),
            ProviderDataCache::default(),
            vec![],
        )
        .unwrap();
    storage.pending.as_mut().unwrap().expires = Instant::now() - Duration::from_secs(1);
    assert!(storage
        .commit_value(&id, storage.data.snapshot.clone())
        .is_err());
    assert_eq!(storage.data.revision, 0);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn only_one_app_instance_can_own_the_store() {
    let directory = directory();
    let storage = Storage::new(directory.clone()).unwrap();
    assert!(Storage::new(directory.clone()).is_err());
    drop(storage);
    assert!(Storage::new(directory.clone()).is_ok());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_repeated_read_reuses_the_derived_view_and_every_edit_is_visible_at_once() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let first = storage.snapshot().unwrap();
    // Nothing changed, so the second read is the same derived view, timestamp included.
    assert_eq!(storage.snapshot().unwrap(), first);
    assert!(first["settings"]["backgroundRefresh"] == false);

    let mut settings = storage.data.settings.clone();
    settings.background_refresh = true;
    let saved = storage.save_settings(settings, false).unwrap();
    assert_eq!(saved["settings"]["backgroundRefresh"], true);
    assert_eq!(
        storage.snapshot().unwrap()["settings"]["backgroundRefresh"],
        true
    );

    storage.erase(Vec::new()).unwrap();
    assert_eq!(
        storage.snapshot().unwrap()["settings"]["backgroundRefresh"],
        false
    );
    fs::remove_dir_all(directory).unwrap();
}

/// Embeds bakeries alike and everything else apart, counting each call.
struct CountingNames(std::sync::atomic::AtomicUsize);

impl crate::search::embeddings::Embedder for CountingNames {
    fn embed(&self, texts: &[String]) -> Option<Vec<Vec<f32>>> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(
            texts
                .iter()
                .map(|text| {
                    if text.contains("Bakery") || text.contains("Patisserie") {
                        vec![1.0, 0.1]
                    } else {
                        vec![0.0, 1.0]
                    }
                })
                .collect(),
        )
    }
}

#[test]
fn deriving_the_view_never_calls_the_embedder_and_a_background_job_fills_the_cache() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    storage.data.snapshot = serde_json::from_str(include_str!(
        "../../../../src/data/fixtures/native-finance.json"
    ))
    .unwrap();
    let coffee = storage
        .data
        .snapshot
        .transactions
        .iter()
        .find(|t| t.id == "coffee")
        .unwrap()
        .clone();
    let purchase = |id: &str, merchant: &str, date: &str| {
        let mut t = coffee.clone();
        t.id = id.into();
        t.merchant = merchant.into();
        t.merchant_entity_id = None;
        t.category = "Shopping".into();
        t.date = date.into();
        t
    };
    storage.data.snapshot.transactions.extend([
        purchase("bakery-1", "Example Bakery", "2026-07-01"),
        purchase("bakery-2", "Example Bakery", "2026-08-01"),
        purchase("patisserie", "Example Patisserie", "2026-09-01"),
    ]);
    storage.data.annotations = ["bakery-1", "bakery-2"]
        .into_iter()
        .map(|id| {
            (
                id.to_owned(),
                Annotation {
                    category: Some("Dining".into()),
                    ..Default::default()
                },
            )
        })
        .collect();
    storage
        .database
        .checkpoint(&storage.data, change::Reason::Start)
        .unwrap();
    let embedder = std::sync::Arc::new(CountingNames(Default::default()));
    storage.merchant_embeddings = crate::search::embeddings::Warmer::new(
        directory.join("embeddings.sqlite3"),
        embedder.clone(),
    );
    let category = |snapshot: &Value| {
        snapshot["transactions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == "patisserie")
            .map(|t| (t["category"].clone(), t["categorySource"].clone()))
            .unwrap()
    };

    // The first view reads an empty cache and leaves the unknown merchant as the provider's.
    let first = storage.snapshot().unwrap();
    assert_eq!(embedder.0.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(category(&first), ("Shopping".into(), "provider".into()));

    // The background job embeds the names the view missed, and the next view uses them.
    storage.merchant_embeddings.warm();
    assert_eq!(embedder.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    let second = storage.snapshot().unwrap();
    assert_eq!(category(&second), ("Dining".into(), "suggested".into()));
    // Reading again never embeds again.
    storage.snapshot().unwrap();
    storage.merchant_embeddings.warm();
    assert_eq!(embedder.0.load(std::sync::atomic::Ordering::SeqCst), 1);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn portable_backup_round_trips_edits_and_invalid_restore_preserves_state() {
    use crate::settings::FinanceSettings;

    let root = directory();
    let directory = root.join("store");
    let backup = root.join("portable.sqlite3");
    let mut storage = Storage::new(directory.clone()).unwrap();
    let named = |name: &str| FinanceSettings {
        account_names: BTreeMap::from([("plaid:one".to_owned(), name.to_owned())]),
        ..Default::default()
    };
    storage.save_settings(named("Everyday"), false).unwrap();
    storage
        .save_annotations(
            BTreeMap::from([(
                "synthetic".into(),
                Annotation {
                    reviewed: Some(true),
                    ..Default::default()
                },
            )]),
            false,
        )
        .unwrap();
    storage.export_backup(&backup, None, None).unwrap();
    assert!(storage.export_backup(&backup, None, None).is_err());
    let original_backup = fs::read(&backup).unwrap();
    storage
        .save_settings(FinanceSettings::default(), false)
        .unwrap();
    storage.import_backup(&backup, None, None).unwrap();
    assert_eq!(storage.data.settings, named("Everyday"));
    assert_eq!(storage.data.annotations["synthetic"].reviewed, Some(true));
    assert_eq!(fs::read(&backup).unwrap(), original_backup);
    let invalid = root.join("invalid.sqlite3");
    fs::write(&invalid, b"not a database").unwrap();
    let revision = storage.data.revision;
    assert!(storage.import_backup(&invalid, None, None).is_err());
    assert_eq!(storage.data.revision, revision);
    assert_eq!(storage.data.settings, named("Everyday"));
    // Writes after restore must target the installed database, not the staging filename.
    storage.save_settings(named("Travel"), false).unwrap();
    drop(storage);
    let reopened = Storage::new(directory).unwrap();
    assert_eq!(reopened.data.settings, named("Travel"));
    assert!(fs::read_dir(
        root.join("store")
            .join(crate::storage::generations::DIRECTORY)
    )
    .unwrap()
    .any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("retained-")));
    drop(reopened);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_backup_restores_whatever_its_size() {
    let root = directory();
    let backup = root.join("large.sqlite3");
    let mut storage = Storage::new(root.join("store")).unwrap();
    storage.export_backup(&backup, None, None).unwrap();
    // SQLite reads only the pages its header counts, so a sparse tail makes the file larger
    // than any cap without writing to disk.
    fs::OpenOptions::new()
        .write(true)
        .open(&backup)
        .unwrap()
        .set_len(600 * 1024 * 1024)
        .unwrap();
    storage.inspect_backup(&backup, None).unwrap();
    storage.import_backup(&backup, None, None).unwrap();
    drop(storage);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_note_on_a_purchase_leaves_investment_summaries_current() {
    let cards = crate::insights::benefits::Catalog::default();
    let row = |id: &str, merchant: &str, category: &str, amount: f64| {
        let mut transaction: crate::finance_contract::Transaction =
            serde_json::from_value(serde_json::json!({
                "id": id, "merchant": merchant, "category": category, "amount": amount,
                "account": "Brokerage", "accountId": "plaid:brokerage",
                "date": "2026-09-01", "pending": false,
            }))
            .unwrap();
        transaction.classification =
            Some(crate::transaction_policy::classify(&transaction, &cards));
        transaction
    };
    let mut snapshot = empty_state().unwrap().snapshot;
    snapshot.transactions = vec![
        row("lunch", "Example Cafe", "Food and Drink", -12.0),
        row("dividend", "Example Fund dividend", "Income", 40.0),
    ];
    let stamp = finances_stamp(&snapshot).unwrap();
    snapshot.transactions[0].note = Some("with a friend".into());
    assert_eq!(finances_stamp(&snapshot).unwrap(), stamp);
    snapshot.transactions[1].amount = 41.0;
    assert_ne!(finances_stamp(&snapshot).unwrap(), stamp);
}

#[test]
fn answering_a_suggestion_past_the_review_cap_still_saves() {
    let directory = directory();
    let mut storage = Storage::new(directory.clone()).unwrap();
    let mut settings = storage.data.settings.clone();
    settings.category_reviews = (0..=2_000)
        .map(|index| {
            (
                format!("gone-{index:04}"),
                crate::settings::CategoryReview {
                    category: "Dining".into(),
                    accepted: index % 2 == 0,
                },
            )
        })
        .collect();
    storage.save_settings(settings, false).unwrap();
    assert_eq!(storage.data.settings.category_reviews.len(), 2_000);
    // The oldest goes: with no saved transaction to date them, the first by id.
    assert!(!storage
        .data
        .settings
        .category_reviews
        .contains_key("gone-0000"));
    drop(storage);
    fs::remove_dir_all(directory).unwrap();
}

mod annotations;
mod documents;
mod generations;
mod replay;
mod scale;
mod sessions;
mod statements;

#[test]
fn a_panic_while_the_store_is_held_leaves_it_usable() {
    let storage = std::sync::Mutex::new(Storage::new(directory()).unwrap());
    let before = storage.lock().unwrap().read_view().unwrap();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = storage.lock().unwrap();
        panic!("a command panicked");
    }));
    assert!(storage.is_poisoned());
    let recovered = Storage::unpoisoned(&storage);
    assert!(!storage.is_poisoned());
    assert_eq!(
        recovered.read_view().unwrap().snapshot.updated_at,
        before.snapshot.updated_at
    );
}
