// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { toast } from 'sonner'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { beginProviderLink, pollProviderLink } from '../lib/api'
import { useProviderLink } from './use-provider-link'

vi.mock('sonner', () => ({
  toast: Object.assign(vi.fn(), { info: vi.fn(), error: vi.fn() }),
}))
vi.mock('../lib/api', () => ({
  beginProviderLink: vi.fn(),
  cancelProviderLink: vi.fn(() => Promise.resolve()),
  pollProviderLink: vi.fn(),
}))

const session = { provider: 'plaid', sessionId: 'session', url: 'https://example.com/link' }
let root: Root
let link: ReturnType<typeof useProviderLink>
const refresh = vi.fn(() => Promise.resolve())
const onConnected = vi.fn()

function Probe() {
  link = useProviderLink({ refresh, onConnected })
  return null
}

beforeEach(async () => {
  vi.clearAllMocks()
  vi.useFakeTimers()
  vi.mocked(beginProviderLink).mockResolvedValue(session)
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<Probe />))
})

afterEach(async () => {
  await act(async () => root.unmount())
  vi.useRealTimers()
  document.body.replaceChildren()
})

it('keeps polling until rust reports the link connected', async () => {
  let polls = 0
  vi.mocked(pollProviderLink).mockImplementation(async () => {
    polls += 1
    return { status: polls === 200 ? 'connected' : 'pending' }
  })
  await act(async () => {
    const connecting = link.connect('plaid')
    await vi.advanceTimersByTimeAsync(200 * 2_000)
    await connecting
  })
  expect(polls).toBe(200)
  expect(refresh).toHaveBeenCalledTimes(1)
  expect(onConnected).toHaveBeenCalledWith('plaid')
  expect(toast.error).not.toHaveBeenCalled()
})

it('shows rust’s expiry once and stops polling', async () => {
  vi.mocked(pollProviderLink).mockRejectedValue(new Error('Connection attempt expired'))
  await act(async () => {
    const connecting = link.connect('plaid')
    await vi.advanceTimersByTimeAsync(10 * 2_000)
    await connecting
  })
  expect(pollProviderLink).toHaveBeenCalledTimes(1)
  expect(toast.error).toHaveBeenCalledTimes(1)
  expect(toast.error).toHaveBeenCalledWith('Connection attempt expired')
  expect(refresh).not.toHaveBeenCalled()
})
