// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { toast } from 'sonner'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { document as record } from '../data/fixtures/records'
import { DocumentDetails, DocumentFigures } from './document-panel-parts'

vi.mock('sonner', () => ({ toast: { error: vi.fn() } }))

const form = record({
  id: 'a'.repeat(64),
  kind: 'taxForm',
  taxYear: 2025,
  fields: [
    { key: 'box1', label: 'Wages', amount: 1_000 },
    { key: 'box2', label: 'Federal tax withheld', amount: 100 },
  ],
})
let root: Root
const onChange = vi.fn()

beforeEach(() => {
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
})

/** Types `text` into `input` as the user would, then leaves it. */
function type(input: HTMLInputElement, text: string) {
  act(() => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  act(() => {
    input.dispatchEvent(new FocusEvent('focusout', { bubbles: true }))
  })
}

const input = (label: string) =>
  document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!

it('sends only the field that changed', async () => {
  await act(async () => root.render(<DocumentFigures document={form} onChange={onChange} />))
  type(input('Federal tax withheld amount'), '120')
  expect(onChange).toHaveBeenCalledWith({
    field: {
      key: 'box2',
      label: 'Federal tax withheld',
      amount: 120,
      edited: true,
      uncertain: false,
    },
  })
})

it('refuses a tax year that is not a year', async () => {
  await act(async () =>
    root.render(
      <DocumentDetails
        document={form}
        accounts={[]}
        accountName={(id) => id}
        detailsRef={null}
        onChange={onChange}
      />,
    ),
  )
  type(input('Tax year'), '20x6')
  expect(onChange).not.toHaveBeenCalled()
  expect(toast.error).toHaveBeenCalledWith('Enter a year such as 2026')
  expect(input('Tax year').value).toBe('2025')
  type(input('Tax year'), '2024')
  expect(onChange).toHaveBeenCalledWith({ taxYear: 2024 })
})
