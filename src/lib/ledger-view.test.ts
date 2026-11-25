import { expect, it } from 'vitest'

import { ledgerView } from './ledger-view'

it('shows single figures and a short table exactly as native code returned them', () => {
  const view = ledgerView({
    name: 'spendingByCategory',
    arguments: { start: '2026-09-01', end: '2026-09-30' },
    result: {
      start: '2026-09-01',
      end: '2026-09-30',
      totalSpending: 1234.5,
      categories: Array.from({ length: 8 }, (_, index) => ({
        category: `Category ${index}`,
        spending: 100 + index,
        transactions: index,
      })),
    },
    units: {
      start: 'date',
      end: 'date',
      totalSpending: 'money',
      category: 'text',
      spending: 'money',
      transactions: 'count',
    },
  })
  expect(view.title).toBe('Spending by category')
  expect(view.scope).toBe('2026-09-01 to 2026-09-30')
  expect(view.facts).toEqual([{ label: 'Total spending', text: '$1,234.50', sensitive: true }])
  expect(view.table?.columns).toEqual(['Category', 'Spending', 'Transactions'])
  expect(view.table?.rows).toHaveLength(6)
  expect(view.table?.rows[0]).toEqual([
    { text: 'Category 0', sensitive: false },
    { text: '$100.00', sensitive: true },
    { text: '0', sensitive: false },
  ])
  expect(view.table?.more).toBe(2)
})

it('names the subject, masks only amounts, and handles results without a list', () => {
  const merchant = ledgerView({
    name: 'merchantHistory',
    arguments: { merchant: 'corner cafe' },
    result: {
      merchant: 'corner cafe',
      from: '2025-10-01',
      transactions: 12,
      netAmount: -480,
      months: [],
    },
    units: { merchant: 'text', from: 'date', transactions: 'count', netAmount: 'money' },
  })
  expect(merchant.scope).toBe('corner cafe · 2025-10-01')
  expect(merchant.facts).toEqual([
    { label: 'Merchant', text: 'corner cafe', sensitive: false },
    { label: 'Transactions', text: '12', sensitive: false },
    { label: 'Net amount', text: '−$480.00', sensitive: true },
  ])
  expect(merchant.table).toBeUndefined()

  const holdings = ledgerView({
    name: 'topHoldings',
    arguments: {},
    result: {
      holdings: [
        {
          accounts: ['A'],
          name: 'Example Fund',
          ticker: 'VTI',
          totalChangePercent: 12.345,
          value: null,
        },
      ],
    },
    units: {
      accounts: 'text',
      name: 'text',
      ticker: 'text',
      totalChangePercent: 'percent',
      value: 'money',
    },
  })
  expect(holdings.table?.rows[0]).toEqual([
    { text: 'VTI', sensitive: false },
    { text: 'Example Fund', sensitive: false },
    { text: '—', sensitive: false },
    { text: '12.35%', sensitive: false },
  ])
  expect(ledgerView({ name: 'somethingNew', arguments: {}, result: {}, units: {} }).title).toBe(
    'Something new',
  )
})

it('formats and masks each figure by the unit native code gave it', () => {
  const trips = ledgerView({
    name: 'trips',
    arguments: {},
    result: {
      trips: [
        {
          destination: 'Austin, TX',
          start: '2026-03-01',
          end: '2026-03-04',
          total: -900,
          gettingThere: -400,
          staying: -300,
          onTheGround: -200,
          perDay: -225,
          transactions: 6,
        },
      ],
    },
    units: {
      destination: 'text',
      start: 'date',
      end: 'date',
      total: 'money',
      gettingThere: 'money',
      staying: 'money',
      onTheGround: 'money',
      perDay: 'money',
      transactions: 'count',
    },
  })
  expect(trips.table?.columns).toEqual(['Destination', 'Start', 'Total', 'Per day'])
  expect(trips.table?.rows[0]?.[3]).toEqual({ text: '−$225.00', sensitive: true })

  const cards = ledgerView({
    name: 'creditCards',
    arguments: {},
    result: { balance: 1200, cards: [], cardsWithoutLimit: 2, limit: 6000, utilizationPercent: 20 },
    units: {
      balance: 'money',
      limit: 'money',
      cardsWithoutLimit: 'count',
      utilizationPercent: 'percent',
    },
  })
  expect(cards.facts).toEqual([
    { label: 'Balance', text: '$1,200.00', sensitive: true },
    { label: 'Cards without limit', text: '2', sensitive: false },
    { label: 'Limit', text: '$6,000.00', sensitive: true },
    { label: 'Utilization percent', text: '20.00%', sensitive: false },
  ])

  const search = ledgerView({
    name: 'searchTransactions',
    arguments: { text: 'cafe' },
    result: {
      matches: 1,
      searchedFrom: '2025-08-30',
      transactions: [
        {
          account: 'Everyday',
          amount: -10,
          category: 'Dining',
          date: '2026-08-12',
          merchant: 'Cafe',
        },
      ],
    },
    units: {
      matches: 'count',
      searchedFrom: 'date',
      account: 'text',
      amount: 'money',
      category: 'text',
      date: 'date',
      merchant: 'text',
    },
  })
  expect(search.scope).toBe('cafe · 2025-08-30')
  expect(search.facts).toEqual([{ label: 'Matches', text: '1', sensitive: false }])
  expect(search.table?.columns).toEqual(['Date', 'Merchant', 'Amount', 'Account'])
})
