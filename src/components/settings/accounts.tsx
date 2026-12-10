import { useQueryClient } from '@tanstack/react-query'
import { open } from '@tauri-apps/plugin-dialog'
import { useMemo, useRef, useState } from 'react'
import { toast } from 'sonner'

import { setFinanceSnapshot, useFinance } from '../../hooks/use-finance'
import { useFinanceEdits, useSettingsSave } from '../../hooks/use-finance-edits'
import { useRefreshFinance } from '../../hooks/use-refresh-finance'
import { percent, secureWebsite } from '../../lib/account-details'
import { accountDisplayName } from '../../lib/account-names'
import { accountStartDate } from '../../lib/account-start-dates'
import { useRegisterActions, type AppAction } from '../../lib/action-system'
import { chooseCatalogCard, readCardRules, saveAccountLink } from '../../lib/api'
import { withoutCredit } from '../../lib/benefit-copy'
import type { CardRules } from '../../lib/bindings/CardRules'
import { cardsWithoutRules } from '../../lib/card-drafts'
import { snapshotToday } from '../../lib/dates'
import { errorMessage } from '../../lib/errors'
import {
  financeSettings,
  withoutAccountPreferences,
  type Settings,
} from '../../lib/finance-settings'
import { formatCurrency, formatShortDay } from '../../lib/format'
import { useExternalLogosEnabled } from '../../lib/logos'
import { manualAccountKinds, type FinanceSettings, type FinanceSnapshot } from '../../lib/schema'
import { parseAmount } from '../../lib/taxes'
import { AccountMark } from '../account-mark'
import { BenefitMark } from '../card-benefits'
import { CardDraftReview, CardRulesChanges } from '../card-rules-draft'
import { FilterSelect } from '../filter-select'
import { Link2, Plus, Search, Trash2, Unlink } from '../icons'
import { SettingsLink } from '../settings-dialog'
import {
  CommittedInput,
  InlineConfirm,
  SettingsBlock,
  SettingsCard,
  SettingsResetButton,
  SettingsRow,
  SettingsSection,
} from '../settings-ui'
import { StatementImports } from '../statement-imports'
import { Button, EmptyState } from '../ui'

export function AccountsSection() {
  const query = useFinance()
  const { updateSettings } = useFinanceEdits()
  const save = useSettingsSave('Could not save account settings')
  const settings = financeSettings(query.data)
  const accountDisplayNames = settings.accountNames

  const reset = (
    <SettingsResetButton
      section="account"
      onReset={() => updateSettings(withoutAccountPreferences)}
      detail="Clear account names, dates, cards, and hidden benefits? Manual accounts stay."
    />
  )

  if (!query.data)
    return (
      <SettingsSection id="accounts" title="Accounts" action={reset}>
        <SettingsCard>
          <SettingsBlock id="account-details" title="Account preferences">
            <EmptyState title={query.isLoading ? 'Loading accounts…' : 'Accounts unavailable'}>
              {query.isLoading ? null : 'Couldn’t load accounts'}
            </EmptyState>
          </SettingsBlock>
        </SettingsCard>
      </SettingsSection>
    )

  const data = query.data
  return (
    <SettingsSection id="accounts" title="Accounts" action={reset}>
      <SettingsCard>
        <CardPreferences data={data} settings={settings} save={save} />
      </SettingsCard>
      <SettingsCard>
        <ManualAccounts data={data} settings={settings} save={save} />
      </SettingsCard>
      <SettingsCard>
        <AccountDetails data={data} settings={settings} save={save} />
      </SettingsCard>
      <SettingsCard>
        <StatementImports data={data} accountNames={accountDisplayNames} />
      </SettingsCard>
      <SettingsCard>
        <LinkedAccounts data={data} accountNames={accountDisplayNames} />
      </SettingsCard>
    </SettingsSection>
  )
}

type SaveSettings = (change: (current: Settings) => FinanceSettings) => Promise<boolean>
type SectionProps = { data: FinanceSnapshot; settings: Settings; save: SaveSettings }

/** Where a product's rules came from, as its row says it. */
export function ruleOriginLabel(rules: CardRules) {
  if (rules.origin === 'user') return 'Yours'
  return rules.applied
    ? `From the card catalog · applied ${formatShortDay(rules.applied)}`
    : 'From the card catalog'
}

/** A card's issuer logo, or a card icon when the rules name no card. */
function CardMark({ account }: { account?: FinanceSnapshot['accounts'][number] }) {
  return (
    <AccountMark
      type="credit"
      institution={account?.institution}
      domain={account && 'domain' in account ? account.domain : undefined}
    />
  )
}

function CardRulesBlock(props: SectionProps) {
  return (
    <SettingsBlock
      id="card-rules"
      title="Card rules"
      description="Each card's benefit terms, applied from the open card catalog. Rules you review or import are yours, and the catalog never changes them."
    >
      <CardRulesList {...props} />
    </SettingsBlock>
  )
}

/**
 * The card products Brief knows the benefit terms of, and the credit cards it has none for.
 * Brief applies them from the open card catalog; rules the user reviews or imports are theirs,
 * and the catalog never changes them. A review opens in place.
 */
function CardRulesList({ data, settings, save }: SectionProps) {
  const client = useQueryClient()
  const [choosing, setChoosing] = useState(false)
  const [drafting, setDrafting] = useState<{ accountId: string; saved?: CardRules }>()
  const review = (accountId: string, saved?: CardRules) => setDrafting({ accountId, saved })
  const [confirmRemove, setConfirmRemove] = useState<string>()
  const [removing, setRemoving] = useState(false)
  const remove = async (product: string) => {
    setRemoving(true)
    const saved = await save((current) => ({
      ...current,
      cardRules: (current.cardRules ?? []).filter((rule) => rule.product !== product),
    }))
    setRemoving(false)
    if (saved) setConfirmRemove(undefined)
  }
  const rules = settings.cardRules ?? []
  const uncovered = cardsWithoutRules(data)
  const names = settings.accountNames
  const cardChoices = settings.cardChoices ?? []
  const choices = new Map(cardChoices.map((choice) => [choice.accountId, choice]))
  const accountOf = (id?: string) => data.accounts.find((candidate) => candidate.id === id)
  const nameOf = (id: string) => {
    const account = accountOf(id)
    return account ? accountDisplayName(account.id, account.name, names) : 'this card'
  }
  const accountFor = (product: string) =>
    Object.entries(settings.benefitCards ?? {}).find(([, assigned]) => assigned === product)?.[0] ??
    settings.spendingAccountId
  const pick = async (accountId: string, catalogId: string) => {
    try {
      setFinanceSnapshot(client, await chooseCatalogCard(accountId, catalogId))
    } catch (error) {
      toast.error('Could not apply that card', { description: errorMessage(error) })
    }
  }
  const latestPick = useRef(pick)
  latestPick.current = pick
  // Set to `choose` below, once it's defined.
  const latestChoose = useRef(async () => {})
  const reviewable = rules.flatMap((rule) => {
    const accountId = accountFor(rule.product)
    return accountId ? [{ rule, accountId }] : []
  })
  const actionKey = JSON.stringify([
    reviewable.map(({ rule, accountId }) => [rule.product, rule.name, accountId]),
    cardChoices,
    uncovered.map(({ id }) => [id, nameOf(id)]),
  ])
  useRegisterActions(
    // oxlint-disable-next-line react-hooks/exhaustive-deps -- keyed by what the actions name
    useMemo<AppAction[]>(() => {
      const uncoveredIds = new Set(uncovered.map(({ id }) => id))
      return [
        ...reviewable.map(({ rule, accountId }) => ({
          id: `cardRules.review.${rule.product}`,
          title: `Review the rules for ${rule.name}`,
          search: 'card rules review benefits catalog edit',
          group: 'Here',
          scope: 'page' as const,
          run: () => review(accountId, rule),
        })),
        ...uncovered.map((account) => ({
          id: `cardRules.find.${account.id}`,
          title: `Find rules for ${nameOf(account.id)}`,
          search: 'card rules benefits find draft catalog credits',
          group: 'Here',
          scope: 'page' as const,
          run: () => review(account.id),
        })),
        ...cardChoices
          .filter(({ accountId }) => uncoveredIds.has(accountId))
          .flatMap(({ accountId, candidates }) =>
            candidates.map((card) => ({
              id: `cardRules.choose.${accountId}.${card.id}`,
              title: `${nameOf(accountId)} is the ${card.name}`,
              search: 'which card is this choose catalog benefits rules',
              group: 'Here',
              scope: 'page' as const,
              run: () => void latestPick.current(accountId, card.id),
            })),
          ),
        {
          id: 'cardRules.import',
          title: 'Import a card rules file',
          search: 'card rules import file json benefits',
          group: 'Here',
          scope: 'page' as const,
          run: () => void latestChoose.current(),
        },
      ]
    }, [actionKey]),
  )
  const choose = async () => {
    setChoosing(true)
    try {
      const path = await open({
        multiple: false,
        directory: false,
        filters: [{ name: 'Card rules', extensions: ['json'] }],
      })
      if (!path) return
      const imported = await readCardRules(path)
      const saved = await save((current) => ({
        ...current,
        cardRules: [
          ...(current.cardRules ?? []).filter(({ product }) => product !== imported.product),
          imported,
        ],
      }))
      if (saved) toast.success(`Imported ${imported.name}`)
    } catch (error) {
      toast.error('Could not import card rules', { description: errorMessage(error) })
    } finally {
      setChoosing(false)
    }
  }
  latestChoose.current = choose
  return (
    <>
      {settings.cardCatalogOff ? (
        <p className="transaction-edit-note">
          The <SettingsLink target="card-catalog">card benefits catalog</SettingsLink> is off, so
          cards get rules only when you add them.
        </p>
      ) : null}
      {rules.length ? (
        <ul className="settings-list">
          {rules.map((rule) => {
            const accountId = accountFor(rule.product)
            return (
              <li className="settings-list-row" key={rule.product}>
                <span className="settings-account-name">
                  <CardMark account={accountOf(accountId)} />
                  <span className="settings-list-copy">
                    <strong>{rule.name}</strong>
                    <small>
                      {accountId ? `${nameOf(accountId)} · ` : ''}
                      {rule.benefits.length} benefits · {ruleOriginLabel(rule)}
                    </small>
                  </span>
                </span>
                {accountId ? (
                  <Button
                    size="compact"
                    variant="ghost"
                    icon={Search}
                    data-command={`cardRules.review.${rule.product}`}
                    onClick={() => review(accountId, rule)}
                  >
                    Review
                  </Button>
                ) : null}
                {rule.origin !== 'user' ? null : confirmRemove === rule.product ? (
                  <InlineConfirm
                    label={`Remove the rules for ${rule.name}`}
                    pending={removing}
                    onCancel={() => setConfirmRemove(undefined)}
                    returnFocus={() =>
                      document.querySelector<HTMLElement>(
                        `[data-rules-remove="${CSS.escape(rule.product)}"]`,
                      )
                    }
                    actions={
                      <Button
                        icon={Trash2}
                        size="compact"
                        variant="destructive"
                        disabled={removing}
                        aria-busy={removing || undefined}
                        onClick={() => void remove(rule.product)}
                      >
                        {removing ? 'Removing…' : 'Remove'}
                      </Button>
                    }
                  >
                    <p>The rules you reviewed or imported go, and nothing brings them back.</p>
                  </InlineConfirm>
                ) : (
                  <Button
                    size="compact"
                    variant="ghost"
                    icon={Trash2}
                    aria-label={`Remove the rules for ${rule.name}`}
                    data-rules-remove={rule.product}
                    onClick={() => setConfirmRemove(rule.product)}
                  >
                    Remove
                  </Button>
                )}
              </li>
            )
          })}
        </ul>
      ) : uncovered.length ? null : (
        <EmptyState>
          {settings.cardCatalogOff
            ? 'No card rules yet.'
            : 'No card rules yet. They apply after the next refresh.'}
        </EmptyState>
      )}
      {uncovered.length ? (
        <ul className="settings-list" aria-label="Cards without rules">
          {uncovered.map((account) => {
            const choice = choices.get(account.id)
            return (
              <li className="settings-list-row" key={account.id}>
                <span className="settings-account-name">
                  <CardMark account={account} />
                  <span className="settings-list-copy">
                    <strong>{accountDisplayName(account.id, account.name, names)}</strong>
                    <small>
                      {account.institution} ·{' '}
                      <span className="is-attention">
                        {choice ? 'Which card is this?' : 'No rules yet'}
                      </span>
                    </small>
                  </span>
                </span>
                {choice ? (
                  <FilterSelect
                    label={`Which card is ${nameOf(account.id)}?`}
                    value=""
                    options={[
                      { value: '', label: 'Choose the card' },
                      ...choice.candidates.map((card) => ({
                        value: card.id,
                        label: `${card.name} · ${card.issuer}`,
                      })),
                    ]}
                    onValueChange={(id) => id && void pick(account.id, id)}
                  />
                ) : null}
                <Button
                  size="compact"
                  variant={choice ? 'ghost' : undefined}
                  icon={Search}
                  data-command={`cardRules.find.${account.id}`}
                  onClick={() => review(account.id)}
                  disabled={drafting?.accountId === account.id}
                >
                  {choice ? 'Search' : 'Find rules'}
                </Button>
              </li>
            )
          })}
        </ul>
      ) : null}
      {drafting ? (
        <CardDraftReview
          key={`${drafting.accountId}:${drafting.saved?.product ?? ''}`}
          accountId={drafting.accountId}
          accountName={nameOf(drafting.accountId)}
          saved={drafting.saved}
          save={save}
          onDone={() => setDrafting(undefined)}
        />
      ) : null}
      {rules.some(({ origin }) => origin === 'user') ? <CardRulesChanges save={save} /> : null}
      <div className="chapter-actions">
        <Button
          size="compact"
          variant="ghost"
          icon={Plus}
          disabled={choosing}
          data-command="cardRules.import"
          onClick={() => void choose()}
        >
          Import a rules file
        </Button>
      </div>
    </>
  )
}

/** The spending card, other cards' benefit products, and which benefits are tracked. */
function CardPreferences({ data, settings, save }: SectionProps) {
  const accountDisplayNames = settings.accountNames
  const spendingAccountId = settings.spendingAccountId ?? ''
  const hiddenBenefits = settings.hiddenBenefitIds
  const externalLogosEnabled = useExternalLogosEnabled()
  const creditAccounts = data.accounts.filter(({ type }) => type === 'credit')
  const selectedSpendingAccount = creditAccounts.some(({ id }) => id === spendingAccountId)
    ? spendingAccountId
    : ''
  // Cards other than the spending card can be tracked under a card product's benefit rules.
  const otherCards = creditAccounts.filter(({ id }) => id !== selectedSpendingAccount)
  const products = data.insights?.benefitProducts ?? []
  return (
    <>
      <SettingsRow
        id="spending-account"
        title="Spending account"
        description="Used for statements and benefits."
      >
        <FilterSelect
          label="Spending account"
          value={selectedSpendingAccount}
          disabled={!creditAccounts.length}
          options={[
            {
              value: '',
              label: creditAccounts.length ? 'Choose an account' : 'No credit accounts',
            },
            ...creditAccounts.map((account) => ({
              value: account.id,
              label: `${accountDisplayName(account.id, account.name, accountDisplayNames)} · ${account.institution}`,
            })),
          ]}
          onValueChange={(accountId) =>
            save((current) => ({ ...current, spendingAccountId: accountId || undefined }))
          }
        />
      </SettingsRow>
      <CardRulesBlock data={data} settings={settings} save={save} />
      {otherCards.length ? (
        <SettingsBlock
          id="card-benefits"
          title="Other cards"
          description="A spending card is listed in Accounts but left out of its totals, like the spending account."
        >
          <ul className="settings-list">
            {otherCards.map((account) => {
              const name = accountDisplayName(account.id, account.name, accountDisplayNames)
              // A spending-only card is one by nature, so there's nothing to choose.
              const spendingOnly = account.balanceSource === 'spendingOnly'
              const spending =
                spendingOnly || (settings.spendingCards?.includes(account.id) ?? false)
              return (
                <li className="settings-list-row" key={account.id}>
                  <span className="settings-list-copy">
                    <strong>{name}</strong>
                    <small>{account.institution}</small>
                  </span>
                  <label className="settings-inline-check">
                    <input
                      type="checkbox"
                      checked={spending}
                      disabled={spendingOnly}
                      aria-label={`${name} is a spending card`}
                      onChange={(event) => {
                        const checked = event.target.checked
                        void save((current) => {
                          const others = (current.spendingCards ?? []).filter(
                            (id) => id !== account.id,
                          )
                          return {
                            ...current,
                            spendingCards: checked ? [...others, account.id] : others,
                          }
                        })
                      }}
                    />
                    Spending card
                  </label>
                  {products.length ? (
                    <FilterSelect
                      label={`Card product for ${name}`}
                      value={settings.benefitCards?.[account.id] ?? ''}
                      options={[
                        { value: '', label: 'Not tracked' },
                        ...products.map(({ id, name: label }) => ({ value: id, label })),
                      ]}
                      onValueChange={(product) =>
                        save((current) => {
                          const { [account.id]: _removed, ...rest } = current.benefitCards ?? {}
                          return {
                            ...current,
                            benefitCards: product ? { ...rest, [account.id]: product } : rest,
                          }
                        })
                      }
                    />
                  ) : null}
                </li>
              )
            })}
          </ul>
        </SettingsBlock>
      ) : null}
      <SettingsBlock
        id="benefit-visibility"
        title="Spending card benefits"
        description="Unchecked benefits are hidden from Benefits and reminders; their credits still count toward the fee."
      >
        <fieldset className="benefit-visibility-settings">
          <legend className="sr-only">Visible spending card benefits</legend>
          <div className="benefit-visibility-options">
            {(data.insights?.benefitOptions ?? []).map((benefit) => (
              <label key={benefit.id}>
                <BenefitMark
                  id={benefit.id}
                  name={benefit.name}
                  logoDomain={benefit.logoDomain}
                  logoUrl={benefit.logoUrl}
                  logoBrand={benefit.logoBrand}
                  category={benefit.category}
                  externalLogosEnabled={externalLogosEnabled}
                />
                <input
                  type="checkbox"
                  checked={!hiddenBenefits.includes(benefit.id)}
                  onChange={(event) => {
                    const visible = event.target.checked
                    void save((current) => ({
                      ...current,
                      hiddenBenefitIds: visible
                        ? current.hiddenBenefitIds.filter((id) => id !== benefit.id)
                        : [...current.hiddenBenefitIds, benefit.id],
                    }))
                  }}
                />
                <span>{withoutCredit(benefit.name)}</span>
              </label>
            ))}
          </div>
        </fieldset>
      </SettingsBlock>
    </>
  )
}

type ManualKind = (typeof manualAccountKinds)[number]

const manualKindLabels: Record<ManualKind, string> = {
  cash: 'Cash',
  brokerage: 'Investments',
  retirement: 'Retirement',
  property: 'Property',
  vehicle: 'Vehicle',
  loan: 'Loan',
}
const manualKind = (value: string): ManualKind | undefined =>
  manualAccountKinds.find((kind) => kind === value)
/** A saved kind in words; one this version doesn't know reads as saved. */
const kindLabel = (value: string) => {
  const known = manualKind(value)
  return known ? manualKindLabels[known] : value
}

/** A labeled field in the manual account forms. */
const field = (label: string, input: React.ReactNode) => (
  <label>
    {label}
    {input}
  </label>
)

/**
 * Accounts no provider reports, each a name, a kind, and dated balances. The latest balance
 * counts toward net worth; a loan counts against it.
 */
function ManualAccounts({ data, settings, save }: SectionProps) {
  const today = snapshotToday(data)
  const [adding, setAdding] = useState(false)
  const [draft, setDraft] = useState({
    name: '',
    kind: 'cash' as ManualKind,
    value: '',
    date: today,
  })
  const [updating, setUpdating] = useState<{ id: string; value: string; date: string }>()
  const accounts = settings.manualAccounts
  // A balance is optional: an account left blank is valued by the statements imported into it.
  const draftValue = draft.value.trim() ? parseAmount(draft.value) : null
  const addAccount = async () => {
    const name = draft.name.trim()
    if (!name || draftValue === undefined || !draft.date) return
    const saved = await save((current) => ({
      ...current,
      manualAccounts: [
        ...current.manualAccounts,
        {
          id: `manual:${crypto.randomUUID()}`,
          name,
          kind: draft.kind,
          entries: draftValue === null ? [] : [{ date: draft.date, value: Math.abs(draftValue) }],
        },
      ],
    }))
    if (!saved) return
    setDraft({ name: '', kind: 'cash', value: '', date: today })
    setAdding(false)
  }
  const addEntry = async () => {
    if (!updating) return
    const value = parseAmount(updating.value)
    if (value === undefined || !updating.date) return
    const { id, date } = updating
    const saved = await save((current) => ({
      ...current,
      manualAccounts: current.manualAccounts.map((account) =>
        account.id === id
          ? {
              ...account,
              entries: [
                ...account.entries.filter((entry) => entry.date !== date),
                { date, value: Math.abs(value) },
              ].toSorted((left, right) => left.date.localeCompare(right.date)),
            }
          : account,
      ),
    }))
    if (saved) setUpdating(undefined)
  }
  const [confirmRemove, setConfirmRemove] = useState<string>()
  const [removing, setRemoving] = useState(false)
  const remove = async (id: string) => {
    setRemoving(true)
    const saved = await save((current) => ({
      ...current,
      manualAccounts: current.manualAccounts.filter((account) => account.id !== id),
    }))
    setRemoving(false)
    if (saved) setConfirmRemove(undefined)
  }
  const kindSelect = (value: ManualKind, onChange: (kind: ManualKind) => void) => (
    <FilterSelect
      label="Kind"
      value={value}
      options={manualAccountKinds.map((kind) => ({ value: kind, label: manualKindLabels[kind] }))}
      onValueChange={(kind) => {
        const known = manualKind(kind)
        if (known) onChange(known)
      }}
    />
  )
  return (
    <SettingsBlock
      id="manual-accounts"
      title="Manual accounts"
      description="Balances you enter yourself count toward net worth from their first entry."
      action={
        adding ? null : (
          <Button icon={Plus} size="compact" onClick={() => setAdding(true)}>
            Add account
          </Button>
        )
      }
    >
      {accounts.length ? (
        <ul className="settings-list">
          {accounts.map((account) => {
            const latest = account.entries.at(-1)
            return (
              <li className="settings-list-row manual-account-row" key={account.id}>
                <span className="settings-list-copy">
                  <strong>{account.name}</strong>
                  <small>
                    {kindLabel(account.kind)} ·{' '}
                    {latest ? (
                      <>
                        {account.kind === 'loan' ? 'owed ' : ''}
                        <span className="sensitive-value">{formatCurrency(latest.value)}</span> as
                        of {latest.date}
                      </>
                    ) : (
                      'valued by its statements'
                    )}
                  </small>
                </span>
                {updating?.id === account.id ? (
                  <form
                    className="manual-account-form"
                    onSubmit={(event) => {
                      event.preventDefault()
                      void addEntry()
                    }}
                  >
                    {field(
                      'Balance',
                      <input
                        inputMode="decimal"
                        autoFocus
                        aria-label={`New balance for ${account.name}`}
                        value={updating.value}
                        onChange={(event) =>
                          setUpdating({ ...updating, value: event.target.value })
                        }
                      />,
                    )}
                    {field(
                      'As of',
                      <input
                        type="date"
                        max={today}
                        aria-label={`Date of the new balance for ${account.name}`}
                        value={updating.date}
                        onChange={(event) => setUpdating({ ...updating, date: event.target.value })}
                      />,
                    )}
                    <span className="settings-button-group">
                      <Button size="compact" variant="ghost" onClick={() => setUpdating(undefined)}>
                        Cancel
                      </Button>
                      <Button
                        size="compact"
                        type="submit"
                        disabled={parseAmount(updating.value) === undefined || !updating.date}
                      >
                        Save balance
                      </Button>
                    </span>
                  </form>
                ) : confirmRemove === account.id ? (
                  <InlineConfirm
                    label={`Remove ${account.name}`}
                    pending={removing}
                    onCancel={() => setConfirmRemove(undefined)}
                    returnFocus={() =>
                      document.querySelector<HTMLElement>(
                        `[data-manual-remove="${CSS.escape(account.id)}"]`,
                      )
                    }
                    actions={
                      <Button
                        icon={Trash2}
                        size="compact"
                        variant="destructive"
                        disabled={removing}
                        aria-busy={removing || undefined}
                        onClick={() => void remove(account.id)}
                      >
                        {removing ? 'Removing…' : 'Remove'}
                      </Button>
                    }
                  >
                    <p>Its dated balances go with it, and nothing brings them back.</p>
                  </InlineConfirm>
                ) : (
                  <span className="settings-button-group">
                    {account.kind === 'brokerage' || account.kind === 'retirement' ? (
                      <label className="settings-inline-check">
                        <input
                          type="checkbox"
                          checked={Boolean(account.tracksSp500)}
                          aria-label={`Estimate ${account.name} from the S&P 500`}
                          onChange={(event) => {
                            const tracksSp500 = event.target.checked
                            void save((current) => ({
                              ...current,
                              manualAccounts: current.manualAccounts.map((manual) =>
                                manual.id === account.id ? { ...manual, tracksSp500 } : manual,
                              ),
                            }))
                          }}
                        />
                        Track the S&amp;P 500
                      </label>
                    ) : null}
                    <Button
                      size="compact"
                      onClick={() => setUpdating({ id: account.id, value: '', date: today })}
                    >
                      Update balance
                    </Button>
                    <Button
                      icon={Trash2}
                      size="compact"
                      variant="ghost"
                      aria-label={`Remove ${account.name}`}
                      data-manual-remove={account.id}
                      onClick={() => setConfirmRemove(account.id)}
                    >
                      Remove
                    </Button>
                  </span>
                )}
              </li>
            )
          })}
        </ul>
      ) : adding ? null : (
        <EmptyState>Nothing entered by hand. A 401(k), a car, or a mortgage goes here.</EmptyState>
      )}
      {adding ? (
        <form
          className="manual-account-form"
          aria-label="New manual account"
          onSubmit={(event) => {
            event.preventDefault()
            void addAccount()
          }}
        >
          {field(
            'Name',
            <input
              autoFocus
              maxLength={80}
              aria-label="Account name"
              value={draft.name}
              onChange={(event) => setDraft({ ...draft, name: event.target.value })}
            />,
          )}
          {field(
            'Kind',
            kindSelect(draft.kind, (kind) => setDraft({ ...draft, kind })),
          )}
          {field(
            draft.kind === 'loan' ? 'Amount owed' : 'Balance',
            <input
              inputMode="decimal"
              aria-label={draft.kind === 'loan' ? 'Amount owed' : 'Balance'}
              placeholder={draft.kind === 'loan' ? undefined : 'From statements'}
              value={draft.value}
              onChange={(event) => setDraft({ ...draft, value: event.target.value })}
            />,
          )}
          {field(
            'As of',
            <input
              type="date"
              max={today}
              aria-label="Balance date"
              value={draft.date}
              onChange={(event) => setDraft({ ...draft, date: event.target.value })}
            />,
          )}
          <span className="settings-button-group">
            <Button size="compact" variant="ghost" onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button
              size="compact"
              type="submit"
              disabled={!draft.name.trim() || draftValue === undefined}
            >
              Add
            </Button>
          </span>
        </form>
      ) : null}
    </SettingsBlock>
  )
}

/** Each account's display name, the day its history starts, and the day it closed. */
function AccountDetails({ data, settings, save }: SectionProps) {
  const accountDisplayNames = settings.accountNames
  const accountStartDates = settings.accountStartDates
  const closedDates = settings.accountClosedDates
  const accounts = [
    ...data.accounts.filter(({ id }) => id !== 'all'),
    ...(data.closedAccounts ?? []),
  ].toSorted(
    (left, right) =>
      left.institution.localeCompare(right.institution) || left.name.localeCompare(right.name),
  )
  const updateName = (accountId: string, name: string) =>
    save((current) => {
      const accountNames = { ...current.accountNames }
      if (name) accountNames[accountId] = name
      else delete accountNames[accountId]
      return { ...current, accountNames }
    })
  const updateStartDate = (accountId: string, date: string) =>
    save((current) => {
      const dates = { ...current.accountStartDates }
      if (date) dates[accountId] = date
      else delete dates[accountId]
      return { ...current, accountStartDates: dates }
    })
  const details = settings.accountDetails ?? {}
  const updateDetails = (accountId: string, change: { website?: string; apy?: number }) =>
    save((current) => {
      const all = { ...current.accountDetails }
      const next = { ...all[accountId], ...change }
      if (!next.website) delete next.website
      if (next.apy == null) delete next.apy
      if (Object.keys(next).length) all[accountId] = next
      else delete all[accountId]
      return { ...current, accountDetails: all }
    })
  const updateClosedDate = (accountId: string, date: string) =>
    save((current) => {
      const dates = { ...current.accountClosedDates }
      if (date) dates[accountId] = date
      else delete dates[accountId]
      return { ...current, accountClosedDates: dates }
    })
  return (
    <SettingsBlock
      id="account-details"
      title="Account details"
      description="A closed account leaves today's totals; its history and activity stay. A website opens from the account's page; an APY shows beside what it earns."
    >
      {accounts.length ? (
        <div className="settings-table">
          <table className="settings-account-table">
            <thead>
              <tr>
                <th scope="col">Account</th>
                <th scope="col">Display name</th>
                <th scope="col">Start date</th>
                <th scope="col">Closed</th>
                <th scope="col">Website</th>
                <th scope="col">APY %</th>
              </tr>
            </thead>
            <tbody>
              {accounts.map((account) => (
                <tr key={account.id} data-closed={closedDates[account.id] ? true : undefined}>
                  <th scope="row">
                    <span className="settings-account-name">
                      <AccountMark
                        type={account.type}
                        institution={account.institution}
                        domain={'domain' in account ? account.domain : undefined}
                      />
                      <span>
                        <strong>{account.name}</strong>
                        <small>{account.institution}</small>
                      </span>
                    </span>
                  </th>
                  <td data-label="Display name">
                    <CommittedInput
                      type="text"
                      maxLength={80}
                      value={accountDisplayNames[account.id] ?? ''}
                      placeholder={account.name}
                      aria-label={`Display name for ${account.name}`}
                      onCommit={(name) => updateName(account.id, name)}
                    />
                  </td>
                  <td data-label="Start date">
                    {/* WebKit reports each valid date while the year is typed, so save on blur. */}
                    <CommittedInput
                      type="date"
                      max={snapshotToday(data)}
                      value={accountStartDate(data, account.id, accountStartDates) ?? ''}
                      aria-label={`Start date for ${account.name}`}
                      onCommit={(date) => updateStartDate(account.id, date)}
                    />
                  </td>
                  <td data-label="Closed">
                    <CommittedInput
                      type="date"
                      max={snapshotToday(data)}
                      value={closedDates[account.id] ?? ''}
                      aria-label={`Closed date for ${account.name}`}
                      onCommit={(date) => updateClosedDate(account.id, date)}
                    />
                  </td>
                  <td data-label="Website">
                    <CommittedInput
                      type="url"
                      maxLength={500}
                      value={details[account.id]?.website ?? ''}
                      placeholder="https://"
                      aria-label={`Website for ${account.name}`}
                      onCommit={(website) =>
                        updateDetails(account.id, { website: secureWebsite(website) })
                      }
                    />
                  </td>
                  <td data-label="APY %">
                    <CommittedInput
                      type="text"
                      inputMode="decimal"
                      maxLength={8}
                      value={details[account.id]?.apy?.toString() ?? ''}
                      aria-label={`APY for ${account.name}`}
                      onCommit={(apy) => updateDetails(account.id, { apy: percent(apy) })}
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <EmptyState>No connected accounts to edit.</EmptyState>
      )}
    </SettingsBlock>
  )
}

/** Accounts two providers report: suggested duplicates to confirm, and confirmed links. */
function LinkedAccounts({
  data,
  accountNames,
}: {
  data: FinanceSnapshot
  accountNames: FinanceSettings['accountNames']
}) {
  const refresh = useRefreshFinance()
  const links = Object.entries(data.accountLinks ?? {})
  const linkedName = (id: string) => {
    const account = data.accounts.find(
      (candidate) => candidate.id === id || candidate.id.endsWith(`:${id}`),
    )
    return account ? accountDisplayName(account.id, account.name, accountNames) : id
  }
  const duplicates = data.possibleDuplicateAccounts ?? []
  const [pending, setPending] = useState(false)
  const [confirmUnlink, setConfirmUnlink] = useState<string>()
  const changeLink = async (plaidAccountId: string, snaptradeAccountId?: string) => {
    if (pending) return
    setPending(true)
    try {
      await saveAccountLink(plaidAccountId, snaptradeAccountId)
      setConfirmUnlink(undefined)
      await refresh()
      toast.success(
        snaptradeAccountId ? 'Accounts linked after provider confirmation' : 'Account link removed',
      )
    } catch (error) {
      toast.error(errorMessage(error))
    } finally {
      setPending(false)
    }
  }
  return (
    <SettingsBlock
      id="linked-accounts"
      title="Linked accounts"
      description="Count an account reported by two providers once."
    >
      {duplicates.length || links.length ? (
        <ul className="settings-list">
          {duplicates.map((candidate) => (
            <li className="settings-list-row" key={candidate.plaidAccountId}>
              <span className="settings-list-copy">
                <strong>Possible duplicate</strong>
                <small>{candidate.description}</small>
              </span>
              <Button
                icon={Link2}
                size="compact"
                disabled={pending}
                onClick={() =>
                  void changeLink(candidate.plaidAccountId, candidate.snaptradeAccountId)
                }
              >
                Confirm same account
              </Button>
            </li>
          ))}
          {links.map(([plaidAccountId]) => (
            <li className="settings-list-row" key={plaidAccountId}>
              <span className="settings-list-copy">
                <strong>{linkedName(plaidAccountId)}</strong>
                <small>Plaid and SnapTrade · counted once</small>
              </span>
              {confirmUnlink === plaidAccountId ? (
                <InlineConfirm
                  label={`Unlink ${linkedName(plaidAccountId)}`}
                  pending={pending}
                  onCancel={() => setConfirmUnlink(undefined)}
                  returnFocus={() =>
                    document.querySelector<HTMLElement>(
                      `[data-account-unlink="${CSS.escape(plaidAccountId)}"]`,
                    )
                  }
                  actions={
                    <Button
                      icon={Unlink}
                      size="compact"
                      variant="destructive"
                      disabled={pending}
                      aria-busy={pending || undefined}
                      onClick={() => void changeLink(plaidAccountId)}
                    >
                      {pending ? 'Unlinking…' : 'Unlink'}
                    </Button>
                  }
                >
                  <p>
                    Each provider’s copy counts on its own again, until you confirm them as one.
                  </p>
                </InlineConfirm>
              ) : (
                <Button
                  icon={Unlink}
                  size="compact"
                  variant="destructive"
                  disabled={pending}
                  data-account-unlink={plaidAccountId}
                  onClick={() => setConfirmUnlink(plaidAccountId)}
                >
                  Unlink
                </Button>
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="settings-copy">No duplicates found.</p>
      )}
    </SettingsBlock>
  )
}
