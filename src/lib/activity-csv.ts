import { activityLocationText, activityMethod, type ActivityItem } from './activity'
import { csvRow, saveExport } from './exports'

export function activityCsv(activities: ActivityItem[]) {
  return (
    [
      [
        'ID',
        'Account ID',
        'Date',
        'Type',
        'Description',
        'Category',
        'Location',
        'Method',
        'Detail',
        'Amount',
        'Pending',
      ],
      ...activities.map((item) => [
        item.id,
        item.accountId,
        item.date,
        item.kind,
        item.title,
        item.category,
        activityLocationText(item.location),
        activityMethod(item),
        item.description ? `${item.detail} · ${item.description}` : item.detail,
        item.amount,
        item.pending,
      ]),
    ]
      .map(csvRow)
      .join('\r\n') + '\r\n'
  )
}

export function activityCsvFilename(accountName: string) {
  const name = accountName
    .replace(/[\p{Cc}/\\:*?"<>|]/gu, '-')
    .replace(/^\.+/, '')
    .trim()
    .slice(0, 60)
  return `${name || 'Account'}-activity.csv`
}

export async function downloadActivityCsv(
  activities: ActivityItem[],
  accountId: string,
  accountName: string,
) {
  const contents = activityCsv(
    accountId === 'all' ? activities : activities.filter((item) => item.accountId === accountId),
  )
  return saveExport(contents, activityCsvFilename(accountName), 'text/csv;charset=utf-8')
}
