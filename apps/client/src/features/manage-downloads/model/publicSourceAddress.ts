import type { DownloadFileDetails } from '../../../shared/platform/downloads'

const youtube = /^https:\/\/www\.youtube\.com\/watch\?v=[\w-]{11}$/
const soundcloud = /^https:\/\/api\.soundcloud\.com\/tracks\/\d{1,20}$/

export function publicSourceAddress(origin: DownloadFileDetails['origin'] | undefined) {
  // Only copy exact public shapes; never navigate to a media URL in the WebView.
  const url = origin?.source_url
  if (!url || origin.confidence !== 'verified_descriptor') return undefined
  if (origin.provider === 'youtube' && youtube.test(url)) return url
  if (origin.provider === 'soundcloud' && soundcloud.test(url)) return url
  return undefined
}
