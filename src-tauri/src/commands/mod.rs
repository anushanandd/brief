//! Tauri commands, grouped by what they act on. A command checks its input and takes the locks
//! it needs; storage, providers, and insights do the work.
pub(crate) mod assistant;
pub(crate) mod backups;
pub(crate) mod card_rules;
pub(crate) mod data_folder;
pub(crate) mod documents;
pub(crate) mod finance;
pub(crate) mod integrations;
pub(crate) mod investments;
pub(crate) mod objects;
pub(crate) mod places;

use tauri::State;

use crate::AppState;

/// Spends the single-use authorization a protected action requires.
fn require_sensitive_authorization(state: &State<'_, AppState>) -> Result<(), String> {
    if state.providers.take_credential_edit_authorization()? {
        Ok(())
    } else {
        Err("Authenticate before changing protected Brief data".into())
    }
}

#[cfg(test)]
mod tests {
    /// Commands Tauri runs on the main thread, each with why it may: none takes the storage
    /// lock or waits on anything slow, so the window never stops painting for it.
    const MAIN_THREAD: &[(&str, &str)] = &[
        ("cancel_foundation_explanation", "sets a cancel flag"),
        ("cancel_provider_link", "drops a pending link from memory"),
        ("contacts_access", "reads an authorization status"),
        ("copy_text", "AppKit's pasteboard wants the main thread"),
        ("get_summary_runs", "reads a list in memory"),
        (
            "reveal_main_window",
            "shows the window, which is main-thread work",
        ),
        (
            "set_command_menu",
            "rebuilds the menu, which is main-thread work",
        ),
        ("stop_holding_chart", "sends a cancel to a socket task"),
        ("stop_market_stream", "sends a cancel to a socket task"),
        ("take_opened_view", "takes a link from memory"),
    ];

    /// A `#[tauri::command]` on a plain `fn` runs on the main thread; one that takes the storage
    /// lock there freezes the window behind any long write. Each must be listed with its reason.
    #[test]
    fn main_thread_commands_are_listed() {
        let mut pending = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
        let mut found = Vec::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(
                    std::fs::read_dir(&path)
                        .unwrap()
                        .map(|entry| entry.unwrap().path()),
                );
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let mut lines = source.lines().map(str::trim);
            while let Some(line) = lines.next() {
                if line != "#[tauri::command]" {
                    continue;
                }
                let signature = lines
                    .by_ref()
                    .find(|line| line.contains("fn "))
                    .unwrap_or_default();
                if !signature.contains("async fn ") {
                    let name = signature
                        .split("fn ")
                        .nth(1)
                        .and_then(|rest| rest.split(['(', '<']).next())
                        .unwrap_or(signature);
                    found.push(name.to_owned());
                }
            }
        }
        let unlisted = found
            .iter()
            .filter(|name| !MAIN_THREAD.iter().any(|(listed, _)| listed == name))
            .collect::<Vec<_>>();
        assert!(
            unlisted.is_empty(),
            "on the main thread without a reason: {unlisted:?}; make them \
             #[tauri::command(async)] or list them"
        );
        let gone = MAIN_THREAD
            .iter()
            .filter(|(listed, _)| !found.iter().any(|name| name == listed))
            .collect::<Vec<_>>();
        assert!(
            gone.is_empty(),
            "listed but not a main-thread command: {gone:?}"
        );
    }
}
