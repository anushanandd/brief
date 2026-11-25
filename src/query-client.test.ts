import { onlineManager } from '@tanstack/react-query'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { queryClient } from './query-client'

afterEach(() => {
  onlineManager.setOnline(true)
  queryClient.clear()
})

describe('the app query client', () => {
  it('reports a failed read once, without trying again', async () => {
    const read = vi.fn().mockRejectedValue(new Error('unavailable'))

    await expect(
      queryClient.fetchQuery({ queryKey: ['test-read'], queryFn: read }),
    ).rejects.toThrow('unavailable')
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('still reads while the webview reports offline, since every read is local', async () => {
    onlineManager.setOnline(false)
    const read = vi.fn().mockResolvedValue('saved')

    await expect(
      queryClient.fetchQuery({ queryKey: ['test-offline'], queryFn: read }),
    ).resolves.toBe('saved')
    expect(read).toHaveBeenCalledTimes(1)
  })
})
