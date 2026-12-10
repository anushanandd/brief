// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, createElement } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, expect, it, vi } from 'vitest'

import { spaceActivates } from '../hooks/use-keyboard-dispatch'
import { useImport } from './documents'

// Each listener the page asks for, resolved by the test when it chooses.
const { attaching, attach } = vi.hoisted(() => {
  const pending: Array<{ resolve: () => void; unlisten: () => void }> = []
  return {
    attaching: pending,
    attach: () =>
      new Promise<() => void>((resolve) => {
        const unlisten = vi.fn()
        pending.push({ resolve: () => resolve(unlisten), unlisten })
      }),
  }
})
vi.mock('@tauri-apps/api/event', () => ({ listen: attach }))
vi.mock('@tauri-apps/api/webview', () => ({
  getCurrentWebview: () => ({ onDragDropEvent: attach }),
}))
vi.mock('../lib/api', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../lib/api')>()),
  isTauri: () => true,
}))

afterEach(() => document.body.replaceChildren())

function Probe() {
  useImport()
  return null
}

it('removes its listeners when the page leaves before they attach', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      createElement(QueryClientProvider, { client: new QueryClient() }, createElement(Probe)),
    ),
  )
  expect(attaching).toHaveLength(2)
  act(() => root.unmount())
  for (const listener of attaching) listener.resolve()
  await act(async () => undefined)
  for (const { unlisten } of attaching) expect(unlisten).toHaveBeenCalledOnce()
  vi.unstubAllGlobals()
})

it("leaves Space to the viewer's buttons and fields, and closes the viewer otherwise", () => {
  const page = document.body.appendChild(document.createElement('button'))
  const viewer = document.body.appendChild(document.createElement('div'))
  viewer.innerHTML =
    '<button>Open in Preview</button><a href="#">Link</a><textarea></textarea>' +
    '<select></select><div contenteditable="true"></div><div class="body"></div>'
  for (const selector of ['button', 'a', 'textarea', 'select', '[contenteditable]'])
    expect(spaceActivates(viewer.querySelector(selector), viewer)).toBe(true)
  expect(spaceActivates(viewer.querySelector('.body'), viewer)).toBe(false)
  // Focus left on the page behind the viewer doesn't keep Space from closing it.
  expect(spaceActivates(page, viewer)).toBe(false)
  expect(spaceActivates(null, viewer)).toBe(false)
})
