import { useQuery, useQueryClient } from '@tanstack/react-query'
import { open } from '@tauri-apps/plugin-dialog'
import { useState } from 'react'
import { toast } from 'sonner'

import { setFinanceSnapshot, snapshotKey } from '../hooks/use-finance'
import { accountDisplayName, type AccountDisplayNames } from '../lib/account-names'
import {
  answerStatementImport,
  confirmStatementRow,
  getStatementImports,
  importStatement,
  isTauri,
  previewStatementImport,
  removeStatementImport,
} from '../lib/api'
import { errorMessage } from '../lib/errors'
import { financeSettings } from '../lib/finance-settings'
import { countOf, formatCurrency, formatDay } from '../lib/format'
import type { FinanceSnapshot, StatementAmounts, StatementPreview } from '../lib/schema'
import {
  reconciliationSummary,
  savedStatementLabel,
  statementCheckLabel,
  statementCountsLabel,
  statementDateRange,
  statementDirections,
} from '../lib/statement-import'
import { FilterSelect } from './filter-select'
import { Check, Trash2, Upload, X } from './icons'
import { InlineConfirm, SettingsBlock } from './settings-ui'
import { Button } from './ui'

export const statementImportsQueryKey = ['statement-imports'] as const

type MissingStatementRow = NonNullable<
  FinanceSnapshot['statementReconciliation']
>[number]['missing'][number]

/** Asks which way a card statement's amounts run, when nothing in the file or Plaid says. */
export function StatementDirectionSelect({
  value,
  disabled,
  onValueChange,
}: {
  value: StatementAmounts | ''
  disabled?: boolean
  onValueChange: (value: StatementAmounts) => void
}) {
  return (
    <FilterSelect
      label="Which way this statement’s amounts run"
      value={value}
      disabled={disabled}
      options={[
        ...(value ? [] : [{ value: '', label: 'Which way do its amounts run?' }]),
        ...statementDirections,
      ]}
      onValueChange={(next) => {
        const chosen = statementDirections.find((direction) => direction.value === next)
        if (chosen) onValueChange(chosen.value)
      }}
    />
  )
}

/** Imports statement files that fill account history from before a provider's first activity. */
export function StatementImports({
  data,
  accountNames,
}: {
  data: FinanceSnapshot
  accountNames: AccountDisplayNames
}) {
  const queryClient = useQueryClient()
  const imports = useQuery({
    queryKey: [...statementImportsQueryKey, ...snapshotKey(data)],
    queryFn: getStatementImports,
    enabled: isTauri(),
  })
  const [choosing, setChoosing] = useState(false)
  const [preview, setPreview] = useState<StatementPreview | null>(null)
  const [accountId, setAccountId] = useState('')
  const [amounts, setAmounts] = useState<StatementAmounts | ''>('')
  const [answering, setAnswering] = useState<string>()
  const [answerError, setAnswerError] = useState<{ id: string; message: string }>()
  const [importing, setImporting] = useState(false)
  const [importError, setImportError] = useState<string>()
  const [confirmRemove, setConfirmRemove] = useState<string>()
  const [removing, setRemoving] = useState(false)
  const [removeError, setRemoveError] = useState<string>()
  const [rowPending, setRowPending] = useState<string>()
  const [rowError, setRowError] = useState<{ rowId: string; message: string }>()

  const nameFor = (id: string) => {
    const account =
      data.accounts.find((candidate) => candidate.id === id) ??
      financeSettings(data).manualAccounts.find((candidate) => candidate.id === id)
    return account
      ? accountDisplayName(account.id, account.name, accountNames)
      : 'Unavailable account'
  }
  const committed = async (snapshot: FinanceSnapshot) => {
    setFinanceSnapshot(queryClient, snapshot)
    await queryClient.invalidateQueries({ queryKey: statementImportsQueryKey })
    await queryClient.invalidateQueries({ queryKey: ['data-health'] })
  }

  const choose = async () => {
    setChoosing(true)
    try {
      const path = await open({
        multiple: false,
        directory: false,
        filters: [{ name: 'Statement', extensions: ['csv', 'xlsx', 'txt'] }],
      })
      if (!path) return
      const next = await previewStatementImport(path)
      setPreview(next)
      setAccountId(next.importedAccountId ?? next.suggestedAccountId ?? '')
      setAmounts('')
      setImportError(undefined)
    } catch (error) {
      toast.error('Could not read statement', { description: errorMessage(error) })
    } finally {
      setChoosing(false)
    }
  }

  const confirmImport = async () => {
    if (!preview || !accountId) return
    setImporting(true)
    setImportError(undefined)
    try {
      await committed(
        await importStatement(preview.draftId, accountId, (asking && amounts) || undefined),
      )
      setPreview(null)
      toast.success('Statement imported')
    } catch (error) {
      setImportError(errorMessage(error))
    } finally {
      setImporting(false)
    }
  }

  const remove = async (id: string) => {
    setRemoving(true)
    setRemoveError(undefined)
    try {
      await committed(await removeStatementImport(id))
      setConfirmRemove(undefined)
      toast.success('Statement removed')
    } catch (error) {
      setRemoveError(errorMessage(error))
    } finally {
      setRemoving(false)
    }
  }

  // A row Plaid never reported joins history only when the user adds it, and can be taken back.
  const review = async (row: MissingStatementRow, confirmed: boolean) => {
    setRowPending(row.rowId)
    setRowError(undefined)
    try {
      await committed(await confirmStatementRow(row.fileId, row.rowId, confirmed))
    } catch (error) {
      setRowError({ rowId: row.rowId, message: errorMessage(error) })
    } finally {
      setRowPending(undefined)
    }
  }
  const missingIn = (fileId: string) =>
    (data.statementReconciliation ?? []).flatMap((account) =>
      account.missing.filter((row) => row.fileId === fileId),
    )

  // A saved statement only the user can settle joins history once answered; true when saved.
  const answer = async (id: string, direction: StatementAmounts) => {
    setAnswering(id)
    setAnswerError(undefined)
    try {
      await committed(await answerStatementImport(id, direction))
      return true
    } catch (error) {
      setAnswerError({ id, message: errorMessage(error) })
      return false
    } finally {
      setAnswering(undefined)
    }
  }

  const fit = preview?.accounts.find((candidate) => candidate.accountId === accountId)
  const asking = fit?.amounts === null
  const blocked = preview?.check.status === 'failed'
  const alreadyImported = Boolean(preview?.importedAccountId)
  const saved = imports.data ?? []

  return (
    <SettingsBlock
      id="statement-history"
      title="Statement history"
      description="Fills history from before Plaid or SnapTrade."
      action={
        <Button
          icon={Upload}
          size="compact"
          disabled={!isTauri() || choosing || importing}
          aria-busy={choosing}
          onClick={() => void choose()}
        >
          {choosing ? 'Reading…' : 'Import…'}
        </Button>
      }
    >
      {preview ? (
        <div className="statement-preview" role="group" aria-label="Import statement">
          <div className="statement-preview-copy">
            <strong>{preview.fileName}</strong>
            <p>
              {[
                preview.label,
                statementDateRange(preview.firstDate, preview.lastDate),
                countOf(preview.rows, 'row'),
              ]
                .filter(Boolean)
                .join(' · ')}
            </p>
            {fit?.moneyIn != null && fit.moneyOut != null ? (
              <p>
                In <span className="sensitive-value">{formatCurrency(fit.moneyIn)}</span> · Out{' '}
                <span className="sensitive-value">{formatCurrency(fit.moneyOut)}</span>
              </p>
            ) : null}
            <p className={`statement-check statement-check-${preview.check.status}`}>
              {statementCheckLabel(preview.check)}
              {preview.datesAssumed ? ' · Dates read month first' : ''}
            </p>
          </div>
          {preview.accounts.length ? (
            <FilterSelect
              label="Account for this statement"
              value={accountId}
              disabled={alreadyImported || importing}
              options={[
                ...(accountId ? [] : [{ value: '', label: 'Choose an account' }]),
                ...preview.accounts.map((candidate) => ({
                  value: candidate.accountId,
                  label: nameFor(candidate.accountId),
                })),
              ]}
              onValueChange={setAccountId}
            />
          ) : null}
          {asking && !alreadyImported ? (
            <StatementDirectionSelect
              value={amounts}
              disabled={importing}
              onValueChange={setAmounts}
            />
          ) : null}
          <small className="statement-preview-detail">
            {alreadyImported
              ? `Already imported to ${nameFor(preview.importedAccountId ?? '')}`
              : !preview.accounts.length
                ? 'Statements with trades need an investment account'
                : fit
                  ? statementCountsLabel(fit.counts, fit.accountId, fit.providerStart)
                  : 'Choose the account this statement is from'}
          </small>
          {importError ? (
            <p className="statement-preview-error" role="alert">
              {importError}
            </p>
          ) : null}
          <div className="settings-button-group">
            <Button
              icon={X}
              size="compact"
              disabled={importing}
              onClick={() => {
                setPreview(null)
                setImportError(undefined)
              }}
            >
              Cancel
            </Button>
            <Button
              icon={Upload}
              size="compact"
              variant="positive"
              disabled={importing || blocked || alreadyImported || !fit || (asking && !amounts)}
              aria-busy={importing}
              onClick={() => void confirmImport()}
            >
              {importing ? 'Importing…' : 'Import'}
            </Button>
          </div>
        </div>
      ) : null}
      {(data.statementReconciliation ?? []).map((reconciled) => {
        const summary = reconciliationSummary(reconciled)
        return (
          <p
            key={reconciled.accountId}
            className={`statement-reconciliation${summary.review ? ' is-warning' : ''}`}
          >
            <strong>{nameFor(reconciled.accountId)}</strong> {summary.headline} · {summary.detail}
          </p>
        )
      })}
      {saved.length ? (
        <ul className="settings-list">
          {saved.map((statement) => (
            <li className="settings-list-row statement-row" key={statement.id}>
              <span className="settings-list-copy">
                <strong>{statement.fileName}</strong>
                <small>
                  {[
                    nameFor(statement.accountId),
                    statementDateRange(statement.firstDate, statement.lastDate),
                    savedStatementLabel(statement),
                  ]
                    .filter(Boolean)
                    .join(' · ')}
                </small>
                {answerError?.id === statement.id ? (
                  <small role="alert">{answerError.message}</small>
                ) : null}
              </span>
              {statement.check && !statement.amounts ? (
                <StatementDirectionSelect
                  value=""
                  disabled={Boolean(answering) || removing}
                  onValueChange={(direction) => void answer(statement.id, direction)}
                />
              ) : null}
              {confirmRemove === statement.id ? (
                <InlineConfirm
                  label="Remove statement"
                  pending={removing}
                  onCancel={() => {
                    setConfirmRemove(undefined)
                    setRemoveError(undefined)
                  }}
                  returnFocus={() =>
                    document.querySelector<HTMLElement>(
                      `[data-statement-remove="${CSS.escape(statement.id)}"]`,
                    )
                  }
                  actions={
                    <Button
                      icon={Trash2}
                      size="compact"
                      variant="destructive"
                      disabled={removing}
                      aria-busy={removing}
                      onClick={() => void remove(statement.id)}
                    >
                      {removing ? 'Removing…' : 'Remove'}
                    </Button>
                  }
                >
                  <p>Its activity leaves your history. You can import it again.</p>
                  {removeError ? <p role="alert">{removeError}</p> : null}
                </InlineConfirm>
              ) : (
                <Button
                  icon={Trash2}
                  size="compact"
                  disabled={removing || importing}
                  aria-label={`Remove ${statement.fileName}`}
                  data-statement-remove={statement.id}
                  onClick={() => {
                    setConfirmRemove(statement.id)
                    setRemoveError(undefined)
                  }}
                >
                  Remove…
                </Button>
              )}
              {missingIn(statement.id).length ? (
                <ul className="statement-review" aria-label="Rows Plaid never reported">
                  {missingIn(statement.id).map((row) => (
                    <li key={row.rowId}>
                      <span>
                        {row.description} · {formatDay(row.date)}
                        {row.confirmed ? ' · In history' : ''}
                      </span>
                      <span className="sensitive-value">{formatCurrency(row.amount)}</span>
                      <Button
                        icon={row.confirmed ? X : Check}
                        size="compact"
                        disabled={Boolean(rowPending)}
                        aria-busy={rowPending === row.rowId || undefined}
                        onClick={() => void review(row, !row.confirmed)}
                      >
                        {rowPending === row.rowId
                          ? 'Saving…'
                          : row.confirmed
                            ? 'Take out'
                            : 'Add to history'}
                      </Button>
                      {rowError?.rowId === row.rowId ? (
                        <p role="alert">{rowError.message}</p>
                      ) : null}
                    </li>
                  ))}
                </ul>
              ) : null}
            </li>
          ))}
        </ul>
      ) : imports.isError ? (
        <p className="statement-preview-error" role="alert">
          Couldn’t load imported statements
        </p>
      ) : null}
    </SettingsBlock>
  )
}
