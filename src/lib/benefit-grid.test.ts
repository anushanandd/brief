import { expect, it } from 'vitest'

import { benefitYearTotals, cardYearTotals } from './benefit-grid'
import type { BenefitHistory, CardBenefits } from './schema'

const year = {
  year: 2026,
  captured: 60,
  planned: 13.99,
  missed: { low: 10, high: 20 },
  left: { low: 0, high: 0 },
}

const dining: BenefitHistory = {
  id: 'dining',
  name: 'Dining',
  recurring: false,
  external: false,
  retired: false,
  periods: [],
  years: [year],
}

it("reads a benefit's year as Rust summed it, and none for a year Rust didn't sum", () => {
  expect(benefitYearTotals(dining, 2026)).toBe(year)
  expect(benefitYearTotals(dining, 2025)).toBeUndefined()
  expect(benefitYearTotals(undefined, 2026)).toBeUndefined()
})

it("reads the card's year over the benefits shown, with what went to someone else", () => {
  const card: Pick<CardBenefits, 'years'> = { years: [{ ...year, forOthers: 20, forYou: 40 }] }
  expect(cardYearTotals(card, 2026)).toMatchObject({ captured: 60, forOthers: 20, forYou: 40 })
  expect(cardYearTotals(card, 2025)).toBeUndefined()
  // Without card rules there is nothing to sum, so "For you" isn't $0.
  expect(cardYearTotals(undefined, 2026)).toBeUndefined()
})
