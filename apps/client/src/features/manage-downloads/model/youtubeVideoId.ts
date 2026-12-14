// Only a single canonical video ID crosses the native boundary, never a URL.
const shortVideoPath = /^\/([^/]+)\/?$/
const youtubeVideoPath = /^\/(?:shorts|live|embed)\/([^/]+)\/?$/
const youtubeIdPattern = /^[\w-]{11}$/

export function youtubeVideoId(value: string): string | undefined {
  try {
    const url = new URL(value.trim())
    if (url.protocol !== 'https:' || url.username || url.password || url.port) return
    let id: string | null | undefined
    if (url.hostname === 'youtu.be') {
      id = shortVideoPath.exec(url.pathname)?.[1]
    } else if (['youtube.com', 'www.youtube.com', 'm.youtube.com', 'music.youtube.com'].includes(url.hostname)) {
      if (url.pathname === '/watch' && url.searchParams.getAll('v').length === 1) id = url.searchParams.get('v')
      else id = youtubeVideoPath.exec(url.pathname)?.[1]
    }
    return id && youtubeIdPattern.test(id) ? id : undefined
  } catch {
    return undefined
  }
}
