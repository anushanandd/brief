# Architecture

Brief is a single-user macOS app built with Tauri. Rust owns everything that touches money or secrets: provider access, credentials, calculations, and saved state. React draws what Rust computed. Nothing runs on a server.

This page covers the rules every part of the code keeps and where the parts live. How a module works is in its header comment, next to the code; when the two disagree, the code is right. What wins when goals conflict is in [PRINCIPLES.md](PRINCIPLES.md).

```text
Plaid · SnapTrade · Alpaca · SEC EDGAR · Alpha Vantage · CNBC RSS · Apple Wallet
                 │  read-only, retried, bounded
                 ▼
      providers ──► staged provider caches
                 │
                 ▼
      financial_engine: typed records, decimal math
                 │
                 ▼
      storage: validate, then commit the state and its change
               to the change log in one SQLite transaction
                 │  on every read
                 ▼
      edits + settings ──► transaction policy ──► insights
                 │  Tauri IPC
                 ▼
      types generated from Rust ──► React Query ──► routes
```

Live market prices take a separate path. They can overlay the saved snapshot on screen, but they never change saved finance data, and a quote a split has already changed waits until a refresh brings the new shares (`market::live_quotes`).

## Rules every part keeps

**Money is computed once, in Rust.** Totals, forecasts, classifications, and reports are computed in Rust, and React only formats them. Each question has one answer everyone reads: the transaction policy pairs transfers (`pair_transfers`), and no other code matches the two sides of a transfer; the policy's `spending` flag says what is spending, and net spending is summed once (`recap::totals`); `calendar::Basis` says which day a row belongs to; the cash line (`cashline`) alone holds bills ahead against cash; one replay of the trades (`financial_engine::replay`) gives every sale's shares, every open lot, and every wash sale, and no other code matches a sale to a purchase.

**Nothing is invented.** A missing, unsupported, or non-USD value stays unavailable. It's never turned into zero, and a total that's missing a part says so. A card statement whose sign nothing settles waits for the user's answer, and a balance history reaches back only through statements that run unbroken into the provider's days (`statements::plan`, `financial_engine::history`).

**The change log is the truth.** Every write is one change in an append-only log, committed in the same transaction as the state it produced. The saved tables are a cache of the log, and replaying the log must rebuild them (`storage::change`, `database::changesets`).

**A refresh is all or nothing.** It is staged, bounded by one deadline, validated, and committed in one transaction (`refresh`). A failure leaves the previous state usable, and a refresh that refreshed no account, as when offline, commits nothing. Plaid's sync cursor only advances once every page and the matching balance request have succeeded.

**Results are deterministic.** They depend only on the saved data, edits, settings, the local calendar day, and, for trips, the flights and stays in the user's own calendars, so tests pin the day and time zone and pass reservations in. A market day is always a New York trading session, and its close, when its prices settle, and which session a price belongs to come only from `session`.

**Secrets stay in Keychain.** Credentials and tokens live only in macOS Keychain. Logs, diagnostics, fixtures, and tests never contain them, raw provider messages, or real financial data. Exporting or restoring a backup needs macOS authentication.

**Billed calls are opt-in.** Plaid's optional products, Liabilities and Investments Transactions, run only once turned on in Settings (`providers::plaid::sync::billed_endpoints`); they are free on Plaid's Trial plan, and a paid plan bills each monthly per connection. Asking a bank for new statements runs only on a check the user asked for (`bank_statements`).

**Rust owns the market data schedule.** Stories, filings, earnings, and model readings are fetched by Rust's jobs (`news_job`, `reading_job`, `close`), never because a page opened, and every SEC and Alpaca request takes a token from its provider's pace (`providers::pace`). A job that saved something new says so (`data-updated`), and pages read the saved data again.

**Nothing is stored where it can't be seen.** Every saved field that holds a value appears in some record's raw view or in a table the Storage page opens, and the `objects` tests check this. An empty field is left out of the raw view.

**Settings that change results** are saved in the finance database (`FinanceSettings`), never in the browser's storage.

**The on-device model has no authority.** Apple Intelligence can quote only what read-only Rust queries returned, and every figure in its answer is checked against them, like for like: every field a query returns has a unit (`assistant_tools::unit`), so a dollar figure matches only money and a date's digits match nothing. In the investment summary it only chooses which sentence of a source to quote and reads each story's stance toward its company, which Brief counts and labels as the press's view. Brief never states a cause in its own words or predicts a price: reasons are quoted from their publishers, and forecasts are labeled as someone else's.

**Outside its own files, Brief writes only to its own calendar.** In macOS Calendar it writes only to its "Brief" calendar, and only to events it made there (`event_calendar`). Only Rust saves which calendar that is, when it finds or makes it; a settings save from the webview can clear it but never point it elsewhere (`Storage::save_settings`). Other calendar events are read for the Calendar page and trips, and never saved; only flights and stays from the user's own calendars reach insights.

## Where data lives

| What                                                                           | Where                                                 |
| ------------------------------------------------------------------------------ | ----------------------------------------------------- |
| The change log, the snapshot, provider caches, statements, edits, and settings | `finance-state.sqlite3`                               |
| Document originals, encrypted, with their key in Keychain                      | `documents.sqlite3`                                   |
| Dated, pre-migration, and replaced copies of the finance database              | `backups/`                                            |
| Credentials and tokens                                                         | macOS Keychain                                        |
| Market prices, news and filings, places, and search embeddings                 | their own `.sqlite3` caches                           |
| Insights and Data health                                                       | computed on every read, never saved                   |
| Display preferences                                                            | the webview's local storage (`src/lib/preference.ts`) |

Only the first two databases matter. The others are caches: if one fails, finance data is unaffected and recovery ignores it.

Every write backs the database up first. Migrations run in one transaction, after a copy of the old version is kept, and a database from a newer build is refused before anything is written. A database that can't be opened is replaced, read-only, by the newest copy that can, and writes stay blocked until it is restored. A restore installs a backup whole, with its log, statements, and saved sessions, through SQLite's Backup API on the open connection, so no file a connection holds is ever renamed; only recovery, where no connection holds the live file, renames a copy into place, and it installs the chosen copy the same way. A backup's document originals go to `documents.sqlite3` first, one at a time, and never into the finance database. `storage::generations` names every copy, and `inventory` lists every file in the data folder with what erasing does to it; erasing removes Brief's events from its calendar first, then what that list says, and nothing it can't reach stops it.

## The interface

React's types are generated from Rust's (ts-rs, into `src/lib/bindings`) and never edited by hand. Data from outside Rust, such as stream messages, local storage, and files, is checked at runtime.

React never computes a total. When a page needs one, such as a spending period or a report, it asks Rust for it. Each route's loader fetches its page's data before the page opens (`src/route-data.ts`), so moving between pages never shows a loading screen. Edits go through a few narrow commands, and each returns the updated snapshot.

Tests and the browser preview read fixtures that Rust writes, so no test computes money itself. The [regen-fixtures skill](.claude/skills/regen-fixtures/SKILL.md) explains how to regenerate them.

## Where the code is

In `src-tauri/src`:

- `providers/`: one module per data source, plus the Keychain vault and shared market sockets. It depends on nothing above it.
- `financial_engine/`: turns provider records into typed accounts, holdings, and history.
- `storage/` and `database/`: the change log, commits, validation, backups, recovery, and the schema.
- `transaction_policy`, `merchants`, `places`, `quality`: what each transaction means, computed on every read.
- `insights/`: everything else computed on read, including reports, benefits, taxes, and the assistant's tools and planner.
- `statements/`, `documents/`: imported statements and documents, read on the Mac.
- `objects/`, `search/`: the object graph, and search.
- `card_drafts/`: drafting card rules from the open catalog and the card's own credits. `card_drafts/apply` applies clear catalog matches by itself and never changes the user's rules.
- `market/`, `summary/`, `session`: live valuation, the investment summary, and trading days.
- `commands/`: the Tauri commands. `native/` holds the Swift bridges to Apple's frameworks.
- `app_update`: finds a newer release on GitHub and installs it when asked; the updater checks its signature first.

In `src`: `lib/api.ts` (IPC), `lib/bindings/` (generated types), `router.tsx` and `route-data.ts`, `pages/` (one per route), `components/`, and `lib/` for view logic.
