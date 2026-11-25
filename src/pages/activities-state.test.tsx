// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { expect, it, vi } from 'vitest'

import { seedSnapshot } from '../data/fixtures/records'
import type { ActivityItem } from '../lib/activity'
import { useActivityFilters } from './activities-state'

const search = {}
vi.mock('@tanstack/react-router', () => ({ useSearch: () => search, useNavigate: () => vi.fn() }))
vi.mock('../hooks/use-reports', () => ({ useReports: () => ({ data: undefined }) }))

it('keeps the sorted ledger across a re-render with the same inputs', async () => {
  const data = seedSnapshot()
  const drawn: ActivityItem[][] = []
  let rerender: (() => void) | undefined
  function Probe() {
    const [, setCount] = useState(0)
    rerender = () => setCount((count) => count + 1)
    drawn.push(useActivityFilters(data).ledger.sorted)
    return null
  }
  const root = createRoot(document.createElement('div'))
  await act(async () => root.render(<Probe />))
  await act(async () => rerender?.())

  expect(drawn.length).toBeGreaterThan(1)
  expect(drawn.at(-1)?.length).toBeGreaterThan(0)
  expect(drawn.at(-1)).toBe(drawn[0])
  await act(async () => root.unmount())
})
