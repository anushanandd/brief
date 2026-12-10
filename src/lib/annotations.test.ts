import { invoke } from '@tauri-apps/api/core'
import { afterEach, expect, it, vi } from 'vitest'

import native from '../data/fixtures/native-finance.json'
import {
  hasLegacyAnnotations,
  loadTransactionAnnotations,
  saveTransactionAnnotations,
} from './annotations'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('./api', () => ({ isTauri: () => true }))
afterEach(() => {
  vi.resetAllMocks()
  vi.unstubAllGlobals()
})

it('skips the native import at launch when renderer storage holds no legacy annotations', async () => {
  vi.stubGlobal('window', { localStorage: { getItem: () => null } })
  expect(hasLegacyAnnotations()).toBe(false)
  expect(await loadTransactionAnnotations()).toEqual({ annotations: {} })
  expect(invoke).not.toHaveBeenCalled()
})

it('imports legacy annotations into Rust when renderer storage still holds them', async () => {
  const stored: Record<string, string> = {
    'brief:transaction-categories': JSON.stringify({ synthetic: 'Travel' }),
  }
  vi.stubGlobal('window', { localStorage: { getItem: (key: string) => stored[key] ?? null } })
  vi.mocked(invoke).mockResolvedValue({
    annotations: { synthetic: { category: 'Travel' } },
    snapshot: native,
  })
  expect(hasLegacyAnnotations()).toBe(true)
  expect(await loadTransactionAnnotations()).toEqual({
    annotations: { synthetic: { category: 'Travel' } },
  })
  expect(invoke).toHaveBeenCalledWith('transaction_annotations', {
    changes: { synthetic: { category: 'Travel' } },
    importing: true,
  })
})

it('returns the native annotation-aware snapshot without interpreting its transactions', async () => {
  const result = {
    annotations: { synthetic: { category: 'Travel' } },
    previous: {},
    snapshot: native,
  }
  vi.mocked(invoke).mockResolvedValue(result)
  expect(await saveTransactionAnnotations({ synthetic: { category: 'Travel' } })).toEqual(result)
  expect(invoke).toHaveBeenCalledWith('transaction_annotations', {
    changes: { synthetic: { category: 'Travel' } },
    importing: false,
  })
})
