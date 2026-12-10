import { toast } from 'sonner'

import { useFinance } from '../../hooks/use-finance'
import { useFinanceEdits, useSettingsSave } from '../../hooks/use-finance-edits'
import { accountDisplayName } from '../../lib/account-names'
import { financeSettings } from '../../lib/finance-settings'
import { formatProseCurrency, formatShortDay } from '../../lib/format'
import type { FinanceSettings } from '../../lib/schema'
import { parseAmount, taxTreatmentLabels } from '../../lib/taxes'
import { AccountMark } from '../account-mark'
import { FilterSelect } from '../filter-select'
import {
  CommittedInput,
  SettingsBlock,
  SettingsCard,
  SettingsResetButton,
  SettingsRow,
  SettingsSection,
} from '../settings-ui'
import { EmptyState } from '../ui'

type FilingStatus = NonNullable<FinanceSettings['taxProfile']>['filingStatus']
type TaxTreatment = keyof typeof taxTreatmentLabels

const treatments: TaxTreatment[] = ['taxable', 'taxDeferred', 'taxFree']
const isTreatment = (value: string | undefined): value is TaxTreatment =>
  treatments.some((treatment) => treatment === value)

const filingStatuses: { value: FilingStatus; label: string }[] = [
  { value: 'single', label: 'Single' },
  { value: 'marriedJoint', label: 'Married filing jointly' },
  { value: 'marriedSeparate', label: 'Married filing separately' },
  { value: 'headOfHousehold', label: 'Head of household' },
]

export function TaxesSection() {
  const query = useFinance()
  const { updateSettings } = useFinanceEdits()
  const save = useSettingsSave('Could not save tax settings')
  const settings = financeSettings(query.data)
  const profile = settings.taxProfile
  const updateProfile = (change: Partial<NonNullable<FinanceSettings['taxProfile']>>) =>
    save((current) =>
      current.taxProfile
        ? { ...current, taxProfile: { ...current.taxProfile, ...change } }
        : current,
    )
  const investmentAccounts = (query.data?.accounts ?? []).filter(
    ({ type }) => type === 'brokerage' || type === 'retirement',
  )
  const retirement = settings.retirement ?? {}
  const updateRetirement = (
    change: (current: NonNullable<FinanceSettings['retirement']>) => FinanceSettings['retirement'],
  ) => save((current) => ({ ...current, retirement: change(current.retirement ?? {}) }))
  const rothAccounts = query.data?.insights?.retirement.rothBasis ?? []
  // A carryover is typed into this tax year, from last year's Schedule D.
  const taxYear = query.data?.insights?.taxes.years[0]?.year ?? new Date().getFullYear()
  const carryover = profile?.carryover?.intoYear === taxYear ? profile.carryover : undefined
  const updateCarryover = (part: 'shortTerm' | 'longTerm', amount: number | undefined) => {
    const next = { shortTerm: carryover?.shortTerm, longTerm: carryover?.longTerm, [part]: amount }
    return updateProfile({
      carryover:
        next.shortTerm === undefined && next.longTerm === undefined
          ? undefined
          : {
              intoYear: taxYear,
              shortTerm: next.shortTerm ?? 0,
              longTerm: next.longTerm ?? 0,
            },
    })
  }

  return (
    <SettingsSection
      id="taxes"
      title="Taxes"
      action={
        <SettingsResetButton
          section="tax"
          onReset={() =>
            updateSettings(
              ({
                taxProfile: _profile,
                accountTaxTreatments: _treatments,
                retirement: _retirement,
                ...rest
              }) => rest,
            )
          }
          detail="Clear tax profile, treatments, and retirement details?"
        />
      }
    >
      <SettingsCard>
        <SettingsRow
          id="tax-filing-status"
          title="Filing status"
          description="Needed for estimates."
        >
          <FilterSelect
            label="Filing status"
            value={profile?.filingStatus ?? ''}
            options={[{ value: '', label: 'Not set' }, ...filingStatuses]}
            onValueChange={(value) =>
              save((current) => {
                const status = filingStatuses.find((option) => option.value === value)?.value
                if (!status) {
                  const { taxProfile: _removed, ...rest } = current
                  return rest
                }
                return {
                  ...current,
                  taxProfile: {
                    taxableIncome: 0,
                    ...current.taxProfile,
                    filingStatus: status,
                  },
                }
              })
            }
          />
        </SettingsRow>
        <SettingsRow
          id="tax-income"
          title="Other taxable income"
          description="After deductions. Start from last year’s Form 1040, line 15."
        >
          <CommittedInput
            type="text"
            inputMode="decimal"
            className="settings-number-input"
            disabled={!profile}
            value={profile ? formatProseCurrency(profile.taxableIncome) : ''}
            placeholder="Dollars"
            aria-label="Other taxable income"
            onCommit={(text) => {
              const amount = parseAmount(text)
              if (amount !== undefined) return updateProfile({ taxableIncome: amount })
              toast.error('Enter an amount in dollars')
              return undefined
            }}
          />
        </SettingsRow>
        <SettingsRow
          id="tax-state-rate"
          title="State income tax"
          description="Flat rate. Optional."
        >
          <CommittedInput
            type="text"
            inputMode="decimal"
            className="settings-number-input"
            disabled={!profile}
            value={profile?.stateRate != null ? `${profile.stateRate}%` : ''}
            placeholder="None"
            aria-label="State income tax rate"
            onCommit={(text) => {
              const rate = parseAmount(text)
              if (!text || (rate !== undefined && rate <= 20))
                return updateProfile({ stateRate: rate })
              toast.error('Enter a rate up to 20%')
              return undefined
            }}
          />
        </SettingsRow>
        {(['shortTerm', 'longTerm'] as const).map((part) => {
          const term = part === 'shortTerm' ? 'Short-term' : 'Long-term'
          const amount = carryover?.[part]
          return (
            <SettingsRow
              key={part}
              id={part === 'shortTerm' ? 'tax-carryover' : 'tax-carryover-long'}
              title={`${term} loss carried into ${taxYear}`}
              description={`From your ${taxYear - 1} Schedule D, line ${part === 'shortTerm' ? 6 : 14}. Optional.`}
            >
              <CommittedInput
                type="text"
                inputMode="decimal"
                className="settings-number-input"
                disabled={!profile}
                value={amount != null ? formatProseCurrency(amount) : ''}
                placeholder="Not set"
                aria-label={`${term} loss carried into ${taxYear}`}
                onCommit={(text) => {
                  const value = parseAmount(text)
                  if (!text || value !== undefined) return updateCarryover(part, value)
                  toast.error('Enter an amount in dollars')
                  return undefined
                }}
              />
            </SettingsRow>
          )
        })}
      </SettingsCard>
      <SettingsCard>
        <SettingsBlock
          id="account-tax-treatment"
          title="Account tax treatment"
          description="Automatic uses the provider’s account type."
        >
          {investmentAccounts.length ? (
            <ul className="settings-list">
              {investmentAccounts.map((account) => {
                const name = accountDisplayName(account.id, account.name, settings.accountNames)
                const chosen = settings.accountTaxTreatments?.[account.id]
                const derived: TaxTreatment = isTreatment(account.taxTreatment)
                  ? account.taxTreatment
                  : account.type === 'retirement'
                    ? 'taxDeferred'
                    : 'taxable'
                return (
                  <li className="settings-list-row" key={account.id}>
                    <span className="settings-list-copy settings-list-copy-inline">
                      <AccountMark
                        type={account.type}
                        institution={account.institution}
                        domain={account.domain}
                      />
                      <span className="settings-list-copy">
                        <strong>{name}</strong>
                        <small>
                          {account.institution}
                          {account.subtype ? ` · ${account.subtype}` : ''}
                        </small>
                      </span>
                    </span>
                    <FilterSelect
                      label={`Tax treatment for ${name}`}
                      value={chosen ?? ''}
                      options={[
                        {
                          value: '',
                          label: chosen
                            ? 'Automatic'
                            : `Automatic · ${taxTreatmentLabels[derived]}`,
                        },
                        ...treatments.map((value) => ({ value, label: taxTreatmentLabels[value] })),
                      ]}
                      onValueChange={(value) =>
                        save((current) => {
                          const treatment = treatments.find((option) => option === value)
                          const { [account.id]: _removed, ...rest } =
                            current.accountTaxTreatments ?? {}
                          return {
                            ...current,
                            accountTaxTreatments: treatment
                              ? { ...rest, [account.id]: treatment }
                              : rest,
                          }
                        })
                      }
                    />
                  </li>
                )
              })}
            </ul>
          ) : (
            <EmptyState>No investment accounts.</EmptyState>
          )}
        </SettingsBlock>
      </SettingsCard>
      <SettingsCard>
        <SettingsRow
          id="retirement-birth-year"
          title="Birth year"
          description="Raises contribution limits from 50."
        >
          <CommittedInput
            type="text"
            inputMode="decimal"
            className="settings-number-input"
            value={retirement.birthYear?.toString() ?? ''}
            placeholder="Not set"
            aria-label="Birth year"
            onCommit={(text) => {
              const year = Number(text)
              if (!text || (Number.isInteger(year) && year >= 1900 && year <= 2200))
                return updateRetirement((current) => ({
                  ...current,
                  birthYear: text ? year : undefined,
                }))
              toast.error('Enter a year, such as 2004')
              return undefined
            }}
          />
        </SettingsRow>
        <SettingsRow
          id="retirement-planned-costs"
          title="Costs you’ll add"
          description="Monthly, on top of today’s spending: rent once you move out, health coverage."
        >
          <CommittedInput
            type="text"
            inputMode="decimal"
            className="settings-number-input"
            value={
              retirement.plannedMonthly != null
                ? formatProseCurrency(retirement.plannedMonthly)
                : ''
            }
            placeholder="Dollars"
            aria-label="Monthly costs you’ll add"
            onCommit={(text) => {
              const amount = parseAmount(text)
              if (!text || amount !== undefined)
                return updateRetirement((current) => ({ ...current, plannedMonthly: amount }))
              toast.error('Enter an amount in dollars')
              return undefined
            }}
          />
        </SettingsRow>
        <SettingsBlock
          id="retirement-earlier-contributions"
          title="Earlier Roth contributions"
          description="Contributions made before Brief’s history of the account. Your custodian’s Form 5498s list them by year."
        >
          {rothAccounts.length ? (
            <ul className="settings-list">
              {rothAccounts.map(({ accountId, since, earlier }) => {
                const account = query.data?.accounts.find(({ id }) => id === accountId)
                const name = accountDisplayName(
                  accountId,
                  account?.name ?? 'Roth IRA',
                  settings.accountNames,
                )
                return (
                  <li className="settings-list-row" key={accountId}>
                    <span className="settings-list-copy">
                      <strong>{name}</strong>
                      <small>{since ? `Before ${formatShortDay(since)}` : 'No activity yet'}</small>
                    </span>
                    <CommittedInput
                      type="text"
                      inputMode="decimal"
                      className="settings-number-input"
                      value={earlier != null ? formatProseCurrency(earlier) : ''}
                      placeholder="Not set"
                      aria-label={`Contributions to ${name} before its history`}
                      onCommit={(text) => {
                        const amount = parseAmount(text)
                        if (!text || amount !== undefined)
                          return updateRetirement(({ earlierContributions = {}, ...current }) => {
                            const { [accountId]: _removed, ...rest } = earlierContributions
                            return {
                              ...current,
                              earlierContributions:
                                amount === undefined ? rest : { ...rest, [accountId]: amount },
                            }
                          })
                        toast.error('Enter an amount in dollars')
                        return undefined
                      }}
                    />
                  </li>
                )
              })}
            </ul>
          ) : (
            <EmptyState>No Roth IRA.</EmptyState>
          )}
        </SettingsBlock>
      </SettingsCard>
    </SettingsSection>
  )
}
