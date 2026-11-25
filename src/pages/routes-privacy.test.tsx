// Screen privacy fails closed: with values hidden, no page may show a personal amount.

import { expect, it } from 'vitest'

import { document } from '../data/fixtures/records'
import { HIDDEN_AMOUNT } from '../lib/format'
import { renderRoute, renderSettings } from './routes.harness'
import { scenario } from './routes.scenario'

const holding = {
  ticker: 'AAA',
  name: 'Alpha fund',
  accountId: 'selected',
  shares: 2,
  price: 50,
  value: 100,
  costBasis: 80,
  unrealizedGain: 20,
  dailyChangePct: 1,
  weeklyChangePct: null,
  weeklyReferencePrice: null,
  weeklyReferenceDate: null,
  totalChangePct: 25,
  instrumentKind: 'equity',
  color: '#fff',
}

/** Removes public market prices and example text in field placeholders, neither of which is personal. */
const withoutPublicPrices = (html: string) =>
  html
    .replaceAll(/<(td|span)[^>]*class="public-market-value"[^>]*>[\s\S]*?<\/\1>/g, '')
    .replaceAll(/placeholder="[^"]*"/g, '')

/** Dollar amounts, with or without a sign, in text or in attributes such as labels. */
const amounts = (html: string) => html.match(/[+−-]?\$\s?\d[\d,]*(\.\d+)?/g) ?? []

it.each([
  '/',
  '/spending',
  '/accounts',
  '/activities',
  '/analytics',
  '/analytics?chart=income',
  '/insights',
  '/taxes',
  '/documents',
  '/calendar',
  '/holdings',
])('shows no personal amount on %s while values are hidden', async (path) => {
  scenario.valuesHidden = true
  scenario.holdings = [holding]
  const html = await renderRoute(path)
  expect(amounts(withoutPublicPrices(html))).toEqual([])
})

it('masks amounts in Settings while values are hidden', async () => {
  scenario.valuesHidden = true
  const html = await renderSettings('/#settings/accounts')
  expect(amounts(html)).toEqual([])
})

it('replaces hidden amounts with one placeholder and keeps public prices visible', async () => {
  scenario.valuesHidden = true
  scenario.holdings = [holding]
  const html = await renderRoute('/')
  expect(html).toContain(HIDDEN_AMOUNT)
  expect(html).toContain('<td class="public-market-value">$50.00</td>')
})

/** The page's text less what screen privacy blurs: elements marked `sensitive-value`. */
const readable = (html: string) =>
  html
    .replaceAll('<!-- -->', '')
    .replaceAll(/<(\w+)[^>]*class="[^"]*\bsensitive-value\b[^"]*"[^>]*>[^<]*<\/\1>/g, '')

it('hides a document’s summary, whose figures no formatter masks', async () => {
  scenario.valuesHidden = true
  // The documents route test's scenario, which Rust has answered.
  const summary = 'A pay statement from Example Services for August.'
  scenario.documents = [
    document({
      id: 'a'.repeat(64),
      fileName: 'Payslip.pdf',
      importedAt: '2026-09-03T00:00:00Z',
      kind: 'payslip',
      taxYear: 2026,
      summary,
    }),
  ]
  const html = await renderRoute(`/documents?document=${'a'.repeat(64)}`)
  expect(html).toContain('Apple Intelligence, on this Mac')
  expect(html).not.toContain(summary)
})

it('hides how much of each retirement limit is used, in the bar and to assistive tech', async () => {
  scenario.valuesHidden = true
  scenario.insights = {
    retirement: {
      year: 2026,
      workplace: {
        accountIds: ['selected'],
        limit: 24_500,
        deferred: 6_000,
        unlabeled: 0,
        employer: 0,
        paychecksLeft: 9,
      },
      ira: [],
      deposits: [],
      buckets: { preTax: 6_000, taxFree: 0, taxable: 0, complete: true },
      rothBasis: [],
      savings: [],
      uncounted: [],
    },
  }
  const html = await renderRoute('/holdings/retirement')
  expect(html).toContain('retirement-limit-track')
  expect(html).not.toContain('aria-valuenow')
  expect(html).not.toMatch(/retirement-limit-track[^>]*>\s*<span style/)
})

it('hides the tax rates, which give away the income bracket', async () => {
  scenario.valuesHidden = true
  scenario.insights = {
    taxes: {
      years: [
        {
          year: 2026,
          interest: 10,
          dividends: {
            total: 0,
            qualified: 0,
            nonQualified: 0,
            unclassified: 0,
            capitalGainDistributions: 0,
          },
          realized: {
            shortTerm: 0,
            longTerm: 0,
            washDisallowed: 0,
            sales: 0,
            unestimatedSales: 0,
            unestimatedProceeds: 0,
          },
          washSales: [],
          tablesAvailable: true,
          partial: false,
          estimate: {
            low: 100,
            high: 100,
            ordinary: 100,
            capitalGains: 0,
            niit: 0,
            state: 0,
            marginalRate: 27,
            capitalGainsRate: 20,
            lossDeduction: 0,
            shortTermCarryover: 0,
            longTermCarryover: 0,
            carryIn: { shortTerm: 0, longTerm: 0 },
          },
        },
      ],
      harvest: [],
      washWindows: [],
      hasProfile: true,
      tablesVersion: '2026-10-07',
      sources: [],
    },
  }
  const html = readable(await renderRoute('/taxes'))
  expect(html).toContain('on interest')
  expect(html).not.toContain('27%')
  expect(html).not.toContain('20%')
})

it('shows amounts again once values are visible', async () => {
  scenario.holdings = [holding]
  const html = await renderRoute('/')
  expect(html).not.toContain(HIDDEN_AMOUNT)
  expect(amounts(withoutPublicPrices(html)).length).toBeGreaterThan(0)
})
