// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { open } from '@tauri-apps/plugin-dialog'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { seedSnapshot } from '../data/fixtures/records'
import {
  answerStatementImport,
  getStatementImports,
  importStatement,
  previewStatementImport,
} from '../lib/api'
import type { StatementPreview, StatementSummary } from '../lib/schema'
import { StatementImports } from './statement-imports'

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }))
vi.mock('../lib/api', async (original) => ({
  ...(await original<typeof import('../lib/api')>()),
  isTauri: () => true,
  answerStatementImport: vi.fn(),
  getStatementImports: vi.fn(),
  importStatement: vi.fn(),
  previewStatementImport: vi.fn(),
}))
vi.mock('sonner', () => ({ toast: { success: vi.fn(), error: vi.fn() } }))

const data = seedSnapshot()
const unverified: StatementPreview['check'] = {
  status: 'unverified',
  totalMatches: null,
  balanceRows: 0,
  balanceExplained: 0,
}
const counts = { added: 2, covered: 0, repeated: 0, pending: 0, missing: 0 }
const preview: StatementPreview = {
  draftId: 'draft',
  fileName: 'card.csv',
  label: null,
  firstDate: '2026-08-01',
  lastDate: '2026-08-20',
  rows: 2,
  trades: 0,
  check: unverified,
  datesAssumed: false,
  suggestedAccountId: 'plaid:card',
  importedAccountId: null,
  accounts: [
    {
      accountId: 'plaid:card',
      counts,
      providerStart: '2026-09-08',
      amounts: null,
      moneyIn: null,
      moneyOut: null,
    },
  ],
}
const saved: StatementSummary = {
  id: 'file',
  fileName: 'saved.csv',
  accountId: 'plaid:card',
  importedAt: '2026-09-10T12:00:00Z',
  firstDate: '2026-08-01',
  lastDate: '2026-08-20',
  rows: 2,
  counts: { ...counts, added: 0 },
  check: unverified,
  amounts: null,
}

let root: Root

beforeEach(async () => {
  Element.prototype.scrollIntoView = vi.fn()
  vi.mocked(answerStatementImport).mockResolvedValue(data)
  vi.mocked(importStatement).mockResolvedValue(data)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.clearAllMocks()
})

async function render(statements: StatementSummary[]) {
  vi.mocked(getStatementImports).mockResolvedValue(statements)
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <StatementImports data={data} accountNames={{}} />
      </QueryClientProvider>,
    ),
  )
}

const button = (text: string) =>
  [...document.querySelectorAll('button')].find((candidate) => candidate.textContent === text)!

/** Picks an answer from the direction question with the keyboard. */
async function answer(label: string) {
  const trigger = document.querySelector<HTMLElement>(
    '[aria-label="Which way this statement’s amounts run"]',
  )!
  await act(async () => trigger.focus())
  await act(async () => {
    trigger.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true }))
  })
  await act(async () => {
    await vi.waitFor(() => expect(document.querySelector('[role="listbox"]')).not.toBeNull())
  })
  const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(
    (candidate) => candidate.textContent === label,
  )!
  await act(async () => option.focus())
  await act(async () => {
    option.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }))
  })
}

it('asks which way a card statement runs before importing it', async () => {
  vi.mocked(open).mockResolvedValue('/synthetic/card.csv')
  vi.mocked(previewStatementImport).mockResolvedValue(preview)
  await render([])
  await act(async () => button('Import…').click())
  await act(async () => {
    await vi.waitFor(() => expect(document.querySelector('.statement-preview')).not.toBeNull())
  })
  // Unsettled, the money in and out isn't shown, and the import waits for the answer.
  expect(document.querySelector('.statement-preview')?.textContent).not.toContain('In ')
  expect(button('Import').disabled).toBe(true)
  await answer('Charges are positive')
  expect(button('Import').disabled).toBe(false)
  await act(async () => button('Import').click())
  expect(importStatement).toHaveBeenCalledWith('draft', 'plaid:card', 'reversed')
})

it('asks the same of a saved statement and says when the answer didn’t save', async () => {
  vi.mocked(answerStatementImport).mockRejectedValueOnce(new Error('Synthetic save failure'))
  await render([saved])
  await act(async () => {
    await vi.waitFor(() =>
      expect(document.body.textContent).toContain(
        'Left out until you say which way its amounts run',
      ),
    )
  })
  await answer('Charges are negative')
  expect(answerStatementImport).toHaveBeenCalledWith('file', 'asPrinted')
  await act(async () => {
    await vi.waitFor(() =>
      expect(document.querySelector('[role="alert"]')?.textContent).toBe('Synthetic save failure'),
    )
  })
  await answer('Charges are positive')
  expect(answerStatementImport).toHaveBeenLastCalledWith('file', 'reversed')
  expect(document.querySelector('[role="alert"]')).toBeNull()
})
