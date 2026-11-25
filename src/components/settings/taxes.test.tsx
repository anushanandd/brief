// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { seedSnapshot } from '../../data/fixtures/records'
import { financeQueryKey } from '../../hooks/use-finance'
import { saveFinanceSettings } from '../../lib/finance-settings'
import type { FinanceSnapshot } from '../../lib/schema'
import { TaxesSection } from './taxes'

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
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))

const base = seedSnapshot()
const snapshot: FinanceSnapshot = {
  ...base,
  settings: {
    ...base.settings,
    taxProfile: {
      filingStatus: 'single',
      taxableIncome: 80_000,
      carryover: { intoYear: 2026, shortTerm: 0, longTerm: 2_000 },
    },
  },
}
let root: ReturnType<typeof createRoot>

beforeEach(async () => {
  vi.mocked(saveFinanceSettings).mockResolvedValue(snapshot)
  const client = new QueryClient()
  client.setQueryData(financeQueryKey, snapshot)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <TaxesSection />
      </QueryClientProvider>,
    ),
  )
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

const input = (label: string) => {
  const found = document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)
  if (!found) throw new Error(`No ${label} field`)
  return found
}
const commit = (label: string, text: string) => {
  Reflect.set(HTMLInputElement.prototype, 'value', text, input(label))
  input(label).dispatchEvent(new Event('input', { bubbles: true }))
  input(label).dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
}

it('saves a loss carried into the tax year by character, keeping the other part', async () => {
  // The year comes from the tax year Rust reports, and each part has its own field.
  expect(input('Long-term loss carried into 2026').value).toBe('$2,000')
  expect(input('Short-term loss carried into 2026').value).toBe('$0')
  await act(async () => commit('Short-term loss carried into 2026', '7,000'))
  expect(saveFinanceSettings).toHaveBeenCalledOnce()
  expect(vi.mocked(saveFinanceSettings).mock.calls[0]?.[0].taxProfile?.carryover).toEqual({
    intoYear: 2026,
    shortTerm: 7_000,
    longTerm: 2_000,
  })
})
