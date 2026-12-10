// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { open } from '@tauri-apps/plugin-dialog'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { toast } from 'sonner'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { cardRules } from '../../data/fixtures/card-drafts'
import { seedSnapshot } from '../../data/fixtures/records'
import { financeQueryKey } from '../../hooks/use-finance'
import { readCardRules } from '../../lib/api'
import { saveFinanceSettings } from '../../lib/finance-settings'
import type { FinanceSnapshot } from '../../lib/schema'
import { AccountsSection } from './accounts'

vi.mock('../../hooks/use-finance', async (original) => {
  const actual = await original<typeof import('../../hooks/use-finance')>()
  const { useQuery } = await import('@tanstack/react-query')
  return {
    ...actual,
    useFinance: () =>
      useQuery<FinanceSnapshot>({ queryKey: actual.financeQueryKey, enabled: false }),
  }
})
vi.mock('../../lib/finance-settings', async (original) => ({
  ...(await original<typeof import('../../lib/finance-settings')>()),
  saveFinanceSettings: vi.fn(),
}))
vi.mock('../../hooks/use-refresh-finance', () => ({ useRefreshFinance: () => vi.fn() }))
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))
vi.mock('../../lib/api', async (original) => ({
  ...(await original<typeof import('../../lib/api')>()),
  readCardRules: vi.fn(),
}))
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))

const base = seedSnapshot()
const snapshot: FinanceSnapshot = {
  ...base,
  settings: {
    ...base.settings,
    manualAccounts: [{ id: 'manual:car', name: 'Test car', kind: 'vehicle', entries: [] }],
  },
}
let root: ReturnType<typeof createRoot>

beforeEach(async () => {
  const client = new QueryClient()
  client.setQueryData(financeQueryKey, snapshot)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <AccountsSection />
      </QueryClientProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

const button = (text: string) => {
  const found = [...document.querySelectorAll('button')].find(
    (candidate) => candidate.textContent === text || candidate.ariaLabel === text,
  )
  if (!found) throw new Error(`No ${text} button`)
  return found
}
const type = (label: string, text: string) => {
  const input = document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)
  Reflect.set(HTMLInputElement.prototype, 'value', text, input)
  input?.dispatchEvent(new Event('input', { bubbles: true }))
}

it('a rejected save keeps the manual-account form and its text', async () => {
  vi.mocked(saveFinanceSettings).mockRejectedValue(new Error('Synthetic save failure'))
  await act(async () => button('Add account').click())
  await act(async () => type('Account name', 'Test savings'))
  await act(async () => button('Add').click())
  expect(saveFinanceSettings).toHaveBeenCalledOnce()
  expect(document.querySelector('form[aria-label="New manual account"]')).not.toBeNull()
  expect(document.querySelector<HTMLInputElement>('[aria-label="Account name"]')?.value).toBe(
    'Test savings',
  )
  await act(async () => button('Update balance').click())
  await act(async () => type('New balance for Test car', '100'))
  await act(async () => button('Save balance').click())
  expect(
    document.querySelector<HTMLInputElement>('[aria-label="New balance for Test car"]')?.value,
  ).toBe('100')
})

it('Remove on a manual account asks first', async () => {
  vi.mocked(saveFinanceSettings).mockResolvedValue(snapshot)
  await act(async () => button('Remove Test car').click())
  expect(saveFinanceSettings).not.toHaveBeenCalled()
  const confirm = document.querySelector('[role="group"][aria-label="Remove Test car"]')
  expect(confirm).not.toBeNull()
  const remove = [...(confirm?.querySelectorAll('button') ?? [])].find(
    ({ textContent }) => textContent === 'Remove',
  )
  await act(async () => remove?.click())
  expect(saveFinanceSettings).toHaveBeenCalledOnce()
  expect(vi.mocked(saveFinanceSettings).mock.calls[0]?.[0].manualAccounts).toEqual([])
})

it('an import that fails to save says so and not “Imported”', async () => {
  vi.mocked(open).mockResolvedValue('/synthetic/rules.json')
  vi.mocked(readCardRules).mockResolvedValue(cardRules([]))
  vi.mocked(saveFinanceSettings).mockRejectedValue(new Error('Synthetic save failure'))
  await act(async () => button('Import a rules file').click())
  expect(saveFinanceSettings).toHaveBeenCalledOnce()
  expect(toast.success).not.toHaveBeenCalled()
  expect(toast.error).toHaveBeenCalledWith('Could not save account settings', {
    description: 'Synthetic save failure',
  })
})
