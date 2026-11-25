import { expect, it } from 'vitest'

import { cents } from './money'

it('rounds to whole cents with halves up, as Rust does', () => {
  // Exact binary halves: up toward positive infinity, on either side of zero.
  expect(cents(0.125)).toBe(13)
  expect(cents(-0.125)).toBe(-12)
})
