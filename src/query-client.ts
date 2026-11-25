import { QueryClient } from '@tanstack/react-query'

/**
 * The app's one query cache: pages read it, and route loaders fill it before pages open. Every
 * read is local IPC, so nothing retries and nothing waits for the webview to report online.
 */
export const queryClient = new QueryClient({
  defaultOptions: {
    queries: { retry: false, networkMode: 'always', refetchOnWindowFocus: false },
    mutations: { networkMode: 'always' },
  },
})
// Price previews are written without an observer, so they'd otherwise go after five minutes.
queryClient.setQueryDefaults(['holding-chart-preview'], { gcTime: Infinity })
