// @vitest-environment jsdom

import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

import { seedSnapshot, transaction } from '../data/fixtures/records'
import { ReviewFlag } from './benefit-grid'

const edits = vi.hoisted(() => ({
  previous: { purchase: { category: 'Dining' } },
  annotate: vi.fn(),
  restore: vi.fn(async () => undefined),
}))
vi.mock('../hooks/use-finance-edits', () => ({
  useFinanceEdits: () => ({ annotate: edits.annotate, restore: edits.restore }),
}))
const undo = vi.hoisted(() => ({ run: undefined as (() => void) | undefined }))
vi.mock('sonner', () => ({
  toast: {
    success: (_: string, options: { action: { onClick: () => void } }) => {
      undo.run = options.action.onClick
    },
    error: vi.fn(),
  },
}))

it('frees its buttons after a decision, and Undo puts back what the decision replaced', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  edits.annotate.mockResolvedValue(edits.previous)
  const purchase = transaction({ id: 'purchase', date: '2026-09-01', amount: -50 })
  const container = document.body.appendChild(document.createElement('div'))
  const root = createRoot(container)
  await act(async () =>
    root.render(
      <ReviewFlag
        item={{ kind: 'unverified-credit', transactionId: 'purchase', benefitId: 'dining' }}
        data={seedSnapshot()}
        transactions={new Map([['purchase', purchase]])}
        onOpen={vi.fn()}
      />,
    ),
  )
  const button = [...container.querySelectorAll('button')].find(
    (candidate) => candidate.textContent === 'A return',
  )
  if (!button) throw new Error('The flag offers A return')
  await act(async () => button.click())
  expect(edits.annotate).toHaveBeenCalledWith({ purchase: { benefitConfirmed: false } })
  // The item can stay in review after the save, so its buttons work again.
  expect(button.disabled).toBe(false)

  await act(async () => undo.run?.())
  expect(edits.restore).toHaveBeenCalledWith(edits.previous)
  expect(edits.annotate).toHaveBeenCalledOnce()
  act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})
