import { afterEach, expect, it, vi } from 'vitest'

import { shortcutInput, shortcutOverlayOpen } from './keyboard'

class Target extends EventTarget {
  constructor(private readonly input: boolean) {
    super()
  }
  closest() {
    return this.input ? this : null
  }
}

afterEach(() => vi.unstubAllGlobals())

it('finds overlays and focused input controls', () => {
  vi.stubGlobal('Element', Target)
  const documentState = {
    querySelectorAll: vi.fn((): Array<{ hasAttribute: (name: string) => boolean }> => []),
  }
  vi.stubGlobal('document', documentState)
  expect(shortcutOverlayOpen()).toBe(false)
  documentState.querySelectorAll.mockReturnValue([{ hasAttribute: () => false }])
  expect(shortcutOverlayOpen()).toBe(true)
  expect(shortcutInput(new Target(true))).toBe(true)
  expect(shortcutInput(new Target(false))).toBe(false)
  expect(shortcutInput(null)).toBe(false)
})

it('counts an open tooltip as no overlay, but still counts another one', () => {
  const tooltip = {
    hasAttribute: (name: string): boolean => name === 'data-base-ui-tooltip-trigger',
  }
  const documentState = { querySelectorAll: vi.fn(() => [tooltip]) }
  vi.stubGlobal('document', documentState)
  expect(shortcutOverlayOpen()).toBe(false)
  documentState.querySelectorAll.mockReturnValue([tooltip, { hasAttribute: () => false }])
  expect(shortcutOverlayOpen()).toBe(true)
})
