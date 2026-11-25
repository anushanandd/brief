// Holdings and Taxes.

import { expect, it } from 'vitest'

import { formatUpdatedAt } from '../lib/format'
import { renderRoute, redirectOf } from './routes.harness'
import { scenario } from './routes.scenario'

it('gives each holding its own page, and lists every security once on the overview', async () => {
  scenario.holdings = [
    {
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
    },
    {
      ticker: 'BBB',
      name: 'Beta asset',
      accountId: 'other',
      shares: 1,
      price: 40,
      value: 40,
      costBasis: 50,
      unrealizedGain: -10,
      dailyChangePct: -1,
      weeklyChangePct: null,
      weeklyReferencePrice: null,
      weeklyReferenceDate: null,
      totalChangePct: -20,
      instrumentKind: 'crypto',
      color: '#fff',
    },
  ]

  scenario.trades = [
    {
      id: 'buy-aaa',
      ticker: 'AAA',
      type: 'Buy',
      date: '2026-09-02',
      amount: -37,
      accountId: 'selected',
      account: 'Selected card',
      units: 1,
      price: 37,
    },
    {
      id: 'sell-bbb',
      ticker: 'BBB',
      type: 'Sell',
      date: '2026-09-01',
      amount: 29,
      accountId: 'other',
      account: 'Other account',
      units: 1,
      price: 29,
    },
  ]
  scenario.insights = {
    securities: [
      {
        ticker: 'AAA',
        name: 'Alpha fund',
        accounts: 1,
        value: 100,
        percent: 71.4,
        gain: 20,
        gainPercent: 25,
      },
      {
        ticker: 'BBB',
        name: 'Beta asset',
        accounts: 1,
        value: 40,
        percent: 28.6,
        gain: -10,
        gainPercent: -20,
      },
    ],
  }
  const html = await renderRoute('/holdings/AAA')
  const heading = html.slice(html.indexOf('<h1'), html.indexOf('</h1>'))
  expect(heading).toContain('href="/holdings"')
  expect(heading).toContain('aria-current="page">AAA')
  // Links from before holdings had their own pages still arrive at the holding.
  expect(redirectOf('/holdings', { search: { ticker: 'BBB' } })).toMatchObject({
    options: { to: '/holdings/$ticker', params: { ticker: 'BBB' } },
  })
  expect(redirectOf('/holdings', { search: {} })).toBeUndefined()
  const selected = await renderRoute('/holdings/BBB')
  expect(selected.slice(selected.indexOf('<h1'), selected.indexOf('</h1>'))).toContain(
    'aria-current="page">BBB',
  )
  // The page's one period is the app's chart range, chosen in the price chart's card.
  expect(html).toMatch(/role="combobox"[^>]*aria-label="Chart range"/)
  expect(html).not.toContain('aria-label="Security price range"')
  const holdingChart = html.slice(html.indexOf('holding-chart-card'))
  const holdingSummary = holdingChart.slice(
    holdingChart.indexOf('chart-summary-row'),
    holdingChart.indexOf('</header>'),
  )
  expect(holdingSummary).not.toContain('chart-range-select')
  expect(holdingSummary).toContain('Change unavailable')
  expect(holdingChart.slice(0, holdingChart.indexOf('chart-summary-row'))).toContain(
    'aria-label="Price chart details"',
  )
  expect(html).not.toContain('aria-label="Chart style"')
  // Your position sits beside the chart.
  const position = html.slice(html.indexOf('position-card'))
  expect(position).toContain('<h2>Your position</h2>')
  expect(position).toContain('71.4%')
  expect(selected).toContain('28.6%')
  expect(html).toContain('<h2>Held in</h2>')
  expect(html).toContain('+25.00%')
  expect(selected).toContain('−20.00%')
  expect(html).toContain('<span>Next earnings</span>')
  expect(html).toContain('<strong>Bought AAA</strong>')
  expect(selected).toContain('<strong>Sold BBB</strong>')
  expect(html).toContain('aria-label="AAA activity"')
  expect(html).toContain('−$37.00')
  expect(html).not.toContain('$29.00')
  expect(selected).toContain('$29.00')
  expect(selected).not.toContain('-$37.00')
  expect(html).not.toContain('aria-label="Held securities"')
  const missing = await renderRoute('/holdings/ZZZ')
  expect(missing).toContain('ZZZ isn’t held')
  expect(missing).toContain('holdings-table-card')

  // The chart beside the position, the menu beside the summary, then news beside where it's
  // held, earnings, and activity.
  const layout = [
    'holding-chart-card',
    'position-card',
    'holdings-table-card',
    'investment-summary-card',
    'holding-news-card',
    'holding-accounts-card',
    'holding-earnings-card',
    'aria-label="AAA activity"',
  ].map((marker) => html.indexOf(marker))
  expect(layout.every((index) => index >= 0)).toBe(true)
  expect(layout).toEqual(layout.toSorted((a, b) => a - b))
  const side = html.slice(html.indexOf('holding-side'))
  expect(side).not.toContain('holding-news-card')
  expect(side).toContain('holding-accounts-card')
  const summaryCard = html.slice(html.indexOf('investment-summary-card'))
  expect(summaryCard).toContain('<h2>Summary</h2>')
  // It needs the desktop app, and the preview says so instead of inventing a period.
  expect(summaryCard).toMatch(/Needs the desktop app\.|No return history for this period\./)
  // The Holdings menu is the selector: the portfolio, retirement, then each holding by value.
  const menu = html.slice(
    html.indexOf('aria-label="Holdings"'),
    html.indexOf('</nav>', html.indexOf('aria-label="Holdings"')),
  )
  expect(menu.indexOf('href="/holdings"')).toBeLessThan(menu.indexOf('href="/holdings/retirement"'))
  expect(menu.indexOf('href="/holdings/retirement"')).toBeLessThan(
    menu.indexOf('href="/holdings/AAA"'),
  )
  expect(menu.indexOf('href="/holdings/AAA"')).toBeLessThan(menu.indexOf('href="/holdings/BBB"'))
  expect(menu.match(/href="\/holdings\/AAA"/g)).toHaveLength(1)
  expect(menu).toMatch(
    /aria-current="page"[^>]*href="\/holdings\/AAA"|href="\/holdings\/AAA"[^>]*aria-current="page"/,
  )
  // The strip of cards it replaced is gone.
  expect(html).not.toContain('account-switcher')
  // The period is chosen in the price chart's card.
  expect(holdingChart).toMatch(/role="combobox"[^>]*aria-label="Chart range"/)
  // Taxes open on request, not on every look at a holding.
  expect(html).not.toContain('<h2>Taxes</h2>')
  expect(html).toMatch(/aria-haspopup="dialog"[^>]*>(<svg[\s\S]*?<\/svg>)?Taxes<\/button>/)
  // What needs attention belongs to the whole portfolio, so only the overview shows it.
  expect(html).not.toContain('<h2>Needs you</h2>')
  const overview = await renderRoute('/holdings')
  const overviewRail = overview.slice(overview.indexOf('aria-label="Holdings"'))
  expect(overviewRail).toMatch(
    /aria-current="page"[^>]*href="\/holdings"|href="\/holdings"[^>]*aria-current="page"/,
  )
  expect(overview).not.toContain('holding-chart-card')
  expect(overview).not.toContain('position-card')
})

it('shows a security held in two accounts once, at its whole position, with each account’s part where it’s held', async () => {
  const position = {
    ticker: 'AAA',
    name: 'Alpha fund',
    price: 50,
    dailyChangePct: 1,
    weeklyChangePct: null,
    weeklyReferencePrice: null,
    weeklyReferenceDate: null,
    instrumentKind: 'equity',
    color: '#fff',
  }
  scenario.holdings = [
    {
      ...position,
      accountId: 'selected',
      shares: 2,
      value: 100,
      costBasis: 80,
      unrealizedGain: 20,
      totalChangePct: 25,
    },
    {
      ...position,
      accountId: 'other',
      shares: 1,
      value: 50,
      costBasis: 30,
      unrealizedGain: 20,
      totalChangePct: 66.67,
    },
  ]
  const home = await renderRoute('/')
  const preview = home.slice(
    home.indexOf('brokerage-holdings-card'),
    home.indexOf('accounts-overview-card'),
  )
  // One row for the ticker, at the two accounts' summed value, as Rust totaled it.
  expect(preview.match(/href="\/holdings\/AAA"/g)).toHaveLength(1)
  expect(preview).toContain('$150.00')
  expect(preview).not.toContain('$100.00')

  const page = await renderRoute('/holdings/AAA')
  const card = page.slice(page.indexOf('position-card'), page.indexOf('holdings-table-card'))
  // The whole position: value, gain on the summed cost, and shares across both accounts.
  expect(card).toContain('$150.00')
  expect(card).toContain('+$40.00')
  expect(card).toContain('+36.36%')
  expect(card).not.toContain('<details')
  // Where it's held shows each account's part with its own gain.
  const held = page.slice(page.indexOf('holding-accounts-card'))
  for (const part of ['$100.00', '$50.00', '+$20.00']) expect(held).toContain(part)
})

it('shows a saved date and provider warning without claiming fresh data', async () => {
  scenario.providerError = true
  const html = await renderRoute('/holdings')
  expect(html).toContain(
    `Saved <time dateTime="2026-09-03T12:00:00Z">${formatUpdatedAt('2026-09-03T12:00:00Z')}</time>`,
  )
  expect(html).toContain('Data needs attention')
  expect(html).toContain('snapshot-freshness warning')
  expect(html).toContain('dateTime="2026-09-03T12:00:00Z"')
})

it('puts the period beside the chart, the holdings menu beside the summary, then what’s ahead beside what needs you, then exposure beside performance', async () => {
  scenario.insights = {
    investmentAttention: {
      flags: [{ kind: 'concentrated', ticker: 'AAA', percent: 40 }],
      earningsWatch: [],
    },
  }
  const overview = await renderRoute('/holdings')
  const order = [
    'investments-portfolio-card',
    'investments-side-card',
    'holdings-table-card',
    'investment-summary-card',
    '<h2>Needs you</h2>',
    '<h2>Exposure</h2>',
    '<h2>Performance</h2>',
  ]
  const positions = order.map((marker) => overview.indexOf(marker))
  expect(Object.fromEntries(order.map((marker) => [marker, overview.includes(marker)]))).toEqual(
    Object.fromEntries(order.map((marker) => [marker, true])),
  )
  expect(positions).toEqual(positions.toSorted((a, b) => a - b))
  // The holdings menu replaces the reports strip; the period card opens the reports.
  expect(overview).toContain('aria-label="Holdings"')
  expect(overview).not.toContain('aria-label="Overview and reports"')
  // The summary has no button: it is made in the background.
  expect(overview).not.toContain('Summarize the news')
  // The period card opens each report for the page's period; returns aren't repeated.
  expect(overview).not.toContain('investment-returns')
  const period = overview.slice(overview.indexOf('investments-side-card'))
  expect(period).toContain('aria-label="Reports"')
  expect(period).toMatch(/href="\/analytics\?chart=realized&amp;[^"]*"/)
  // One period, the app's chart range chosen in the portfolio card, decides every card.
  const portfolio = overview.slice(overview.indexOf('investments-portfolio-card'))
  expect(portfolio).toMatch(/role="combobox"[^>]*aria-label="Chart range"/)
  expect(overview.match(/aria-label="Chart range"/g)).toHaveLength(1)
  expect(overview).not.toContain('aria-label="Investment account"')
  expect(overview).not.toContain('aria-label="Summary period"')
  // The page that briefly split this one off now leads back here.
  expect(redirectOf('/holdings/performance', {})).toMatchObject({ options: { to: '/holdings' } })
})

const taxYear2026 = {
  year: 2026,
  interest: 18.42,
  dividends: {
    total: 128.19,
    qualified: 34.03,
    nonQualified: 0,
    unclassified: 94.16,
    capitalGainDistributions: 40,
  },
  realized: {
    shortTerm: -412.3,
    longTerm: 620.4,
    washDisallowed: 0,
    sales: 2,
    unestimatedSales: 0,
    unestimatedProceeds: 0,
  },
  washSales: [],
  tablesAvailable: true,
  partial: false,
}

it('previews the 1099s and asks for a tax profile before estimating', async () => {
  scenario.insights = {
    taxes: {
      years: [
        {
          ...taxYear2026,
          washSales: [
            {
              saleId: 'wash',
              ticker: 'CCC',
              accountId: 'selected',
              date: '2026-08-01',
              loss: -100,
              disallowed: 100,
              replacementTradeIds: ['buy'],
              permanent: false,
            },
          ],
        },
      ],
      harvest: [
        { ticker: 'AAA', accountId: 'selected', shortTermLoss: -600, longTermLoss: 0, loss: -600 },
      ],
      washWindows: [
        {
          saleId: 'sale',
          ticker: 'BBB',
          accountId: 'selected',
          soldOn: '2026-09-10',
          until: '2026-10-10',
          loss: -50,
        },
      ],
      hasProfile: false,
      tablesVersion: '2026-10-07',
      sources: ['Rev. Proc. 2025-32'],
    },
  }
  const html = (await renderRoute('/taxes')).replaceAll('<!-- -->', '')
  expect(html).toContain('1099 preview')
  expect(html).toMatch(/<dt>Capital gain distributions<\/dt><dd>.*?\$40\.00/)
  expect(html).toContain('Add tax profile')
  expect(html).toContain('href="#settings/tax-filing-status"')
  expect(html).toContain('Don’t buy BBB through Oct 10')
  expect(html).toContain('href="/holdings/AAA"')
  // The figure is what investment income adds, not the year's whole tax.
  expect(html).toContain('Tax on investment income · 2026')
  // Brief's lots don't carry a wash sale's loss into the replacement shares' cost.
  expect(html).toContain(
    'deferred to the shares bought back, whose cost in Brief’s lots leaves it out',
  )
})

it('shows an estimate as a range while dividends are unclassified', async () => {
  scenario.insights = {
    taxes: {
      years: [
        {
          ...taxYear2026,
          estimate: {
            low: 1_170,
            high: 1_510,
            ordinary: 660,
            capitalGains: 525,
            niit: 0,
            state: 325,
            marginalRate: 27,
            capitalGainsRate: 20,
            lossDeduction: 3_000,
            shortTermCarryover: 0,
            longTermCarryover: 2_000,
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
  const html = (await renderRoute('/taxes')).replaceAll('<!-- -->', '')
  expect(html).toContain('$1,170.00 – $1,510.00')
  expect(html).toContain(
    '<span class="sensitive-value">27%</span> on interest, <span class="sensitive-value">20%</span> on',
  )
  expect(html).toContain('A range until dividends are classified.')
  expect(html).not.toContain('Add tax profile')
  // What carries out keeps its character; what came in from 2025 isn't known.
  expect(html).toContain('Carries to 2027')
  expect(html).toContain('$2,000.00 long-term')
  expect(html).toContain('Leaves out any loss carried from 2025.')
  expect(html).toContain('href="#settings/tax-carryover"')
  // Without a pay statement this year, the typed income is the only basis.
  expect(html).toContain('Stacked on the taxable income you typed')
  expect(html).not.toContain('aria-label="Withholding"')
})

it('projects withholding from pay statements, with each test that can’t run unavailable', async () => {
  scenario.insights = {
    taxes: {
      years: [taxYear2026],
      harvest: [],
      washWindows: [],
      hasProfile: true,
      tablesVersion: '2026-10-07',
      sources: [],
      withholding: {
        year: 2026,
        basis: [
          {
            employer: 'EXAMPLE EMPLOYER',
            documentId: 'a'.repeat(64),
            date: '2026-09-30',
            period: 18,
            periods: 24,
            wagesToDate: 64_800,
            withheldToDate: 9_000,
            projectedWages: 86_400,
            projectedWithholding: 12_000,
            projectedMedicareWages: 86_400,
          },
        ],
        uncountedEmployers: [],
        projectedWages: 86_400,
        projectedWithholding: 12_000,
        filingStatus: 'single',
        projectedTax: 10_000,
        difference: 2_000,
        currentYear: { percent: 90, tax: 10_000, required: 9_000, met: true },
        priorYear: { percent: 100 },
        met: 'currentYear',
        fromLastYear: false,
      },
    },
  }
  const html = (await renderRoute('/taxes')).replaceAll('<!-- -->', '')
  expect(html).toContain('aria-label="Withholding"')
  expect(html).toContain('pay statement dated')
  expect(html).toContain('18 of 24 pay periods')
  expect(html).toContain('Filing status from your tax profile')
  // Without last year's history, nothing still to come is guessed.
  expect(html).toContain('so far only, since saved history doesn’t cover last year')
  expect(html).toContain('Met: 90% of this year’s tax')
  // Last year's tax isn't known, so its test says what it needs.
  expect(html).toContain('needs every W-2 from last year')
  expect(html).toContain('data-command="taxes.withholding.toggle"')
})

it('opens Retirement from the strip with each limit, what waits for a choice, and what is unavailable', async () => {
  scenario.insights = {
    retirement: {
      year: 2026,
      workplace: {
        accountIds: ['selected'],
        limit: 24_500,
        deferred: 6_000,
        unlabeled: 0,
        employer: 1_200,
        through: '2026-08-28',
        paychecksLeft: 9,
        projected: 10_500,
        perPaycheckToMax: 2_055.55,
      },
      ira: [
        { taxYear: 2025, contributed: 7_000, limit: 7_000, remaining: 0, deadline: '2026-04-15' },
        { taxYear: 2026, contributed: 3_500, deadline: '2027-04-15' },
      ],
      deposits: [
        {
          transactionId: 'roth-in',
          accountId: 'other',
          date: '2026-02-10',
          amount: 1_000,
          flow: 'contribution',
          years: [2025, 2026],
          chosen: false,
          stated: false,
          waiting: true,
        },
        {
          transactionId: 'roth-may',
          accountId: 'other',
          date: '2026-05-12',
          amount: 2_500,
          flow: 'contribution',
          years: [2026],
          countsFor: 2026,
          chosen: false,
          stated: false,
          waiting: false,
        },
      ],
      buckets: { preTax: 6_000, taxFree: 9_000, taxable: 0, complete: false },
      rothBasis: [
        { accountId: 'other', since: '2025-06-01', contributed: 4_500, withdrawn: 0, basis: 4_500 },
      ],
      savings: [
        {
          year: 2026,
          from: '2026-01-01',
          through: '2026-09-03',
          partial: false,
          takeHome: 40_000,
          spending: 20_000,
          deferred: 6_000,
          espp: 0,
          rate: 56.52,
        },
      ],
      uncounted: [],
    },
  }
  const html = (await renderRoute('/holdings/retirement')).replaceAll('<!-- -->', '')
  expect(html).toContain('href="/holdings/retirement"')
  expect(html).toContain('Selected card · 2026')
  expect(html).toContain('of $24,500.00')
  expect(html).toContain('$2,055.55 a paycheck to max, 9 left')
  expect(html).toContain('$1,200.00 from your employer, outside the limit')
  expect(html).toContain('2026 limits aren’t published yet')
  expect(html).toContain('Until Apr 15, 2027')
  expect(html).toContain('Can count for 2025 or 2026')
  expect(html).toContain('aria-label="Where the Feb 10 deposit counts"')
  // A deposit Brief placed reads as where it counts, and can still be changed.
  expect(html).toContain('aria-label="Where the May 12 deposit counts"')
  expect(html).toContain('>Counts for 2026<')
  expect(html).toContain('56.5%')
  expect(html).toContain('href="#settings/retirement-earlier-contributions"')
  expect(html).toContain('An account has no value, so these are incomplete.')
  expect(html).toContain('Needs a full year of spending history.')
})
