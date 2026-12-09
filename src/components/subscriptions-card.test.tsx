import {
  createMemoryHistory,
  createRootRoute,
  createRouter,
  RouterProvider,
} from '@tanstack/react-router'
import type { ReactNode } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'

import { benefitActivity, insights } from '../data/fixtures/insights'
import { emptySnapshot, transaction } from '../data/fixtures/records'
import type { FinanceSnapshot } from '../lib/schema'
import { SubscriptionsCard } from './subscriptions-card'

async function render(element: ReactNode) {
  const route = createRootRoute({ component: () => element })
  const router = createRouter({
    routeTree: route,
    history: createMemoryHistory({ initialEntries: ['/'] }),
  })
  await router.load()
  return renderToStaticMarkup(<RouterProvider router={router} />)
}

const snapshot = (subscriptions?: FinanceSnapshot['insights']): FinanceSnapshot => ({
  ...emptySnapshot(),
  updatedAt: '2026-09-18T12:00:00Z',
  netWorth: 0,
  accounts: [],
  insights: subscriptions,
})

it('lists native subscriptions with the native monthly total', async () => {
  const html = await render(
    <SubscriptionsCard
      data={snapshot(
        insights({
          subscriptions: {
            monthly: -20,
            creditedMonthly: 0,
            netMonthly: -20,
            items: [
              {
                recurringId: 'storage',
                title: 'Example Storage',
                amount: -120,
                monthlyAmount: -10,
                frequency: 'Yearly',
                nextDate: '2027-03-02',
                pending: false,
                sourceTransactionId: 'storage-1',
                priceChange: {
                  previous: -100,
                  latest: -120,
                  changedOn: '2026-03-02',
                  transactionId: 'storage-1',
                },
              },
            ],
          },
        }),
      )}
    />,
  )
  expect(html).toContain('Example Storage')
  expect(html).toContain('Yearly')
  expect(html).toContain('$20.00')
  expect(html).toContain('aria-label="Example Storage charge: −$120.00"')
  // A price change says what it was and when it changed.
  expect(html).toMatch(/ · up from <span class="sensitive-value">\$100\.00<\/span> on Mar 2/)
})

it('asks for a refresh when native insights are unavailable', async () => {
  const html = await render(<SubscriptionsCard data={snapshot()} />)
  expect(html).toContain('Refresh to see subscriptions.')
})

it('says when a card benefit credited the latest charge', async () => {
  const html = await render(
    <SubscriptionsCard
      data={{
        ...snapshot(
          insights({
            subscriptions: {
              monthly: -25,
              creditedMonthly: 10,
              netMonthly: -15,
              items: [
                {
                  recurringId: 'stream',
                  title: 'Example Stream',
                  amount: -10,
                  monthlyAmount: -10,
                  frequency: 'Monthly',
                  nextDate: '2026-10-02',
                  pending: false,
                  sourceTransactionId: 'stream-1',
                },
              ],
            },
            benefits: {
              accountId: 'card',
              product: 'example-card',
              productName: 'Example Card',
              windows: [],
              useFirst: [],
              history: [],
              years: [],
              review: [],
              activity: [
                benefitActivity({
                  id: 'stream-1',
                  kind: 'purchase',
                  amount: -10,
                  benefitName: 'Streaming',
                  credit: { state: 'credited', amount: 10 },
                }),
              ],
            },
          }),
        ),
        transactions: [transaction({ id: 'stream-1', date: '2026-09-02', amount: -10 })],
      }}
    />,
  )
  expect(html).toContain('title="Streaming · Credited $10.00">Credited<span class="sr-only">')
  // The heading gives what's left to pay after credits, then the credits.
  expect(html).toMatch(
    /\$15\.00<\/span>\/mo \(<span class="sensitive-value">\$10\.00<\/span> credited\)/,
  )
})
