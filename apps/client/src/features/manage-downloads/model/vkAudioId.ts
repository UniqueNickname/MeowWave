// The native boundary receives an exact owner/audio ID, never a URL or token.
const leadingSlash = /^\//
const track = /^audio(-?[1-9]\d{0,18}_[1-9]\d{0,18})$/
const hosts = ['vk.com', 'www.vk.com', 'm.vk.com', 'vk.ru', 'www.vk.ru', 'm.vk.ru', 'music.vk.com']

export function vkAudioId(value: string): string | undefined {
  try {
    const url = new URL(value.trim())
    if (url.protocol !== 'https:' || url.username || url.password || url.port || !hosts.includes(url.hostname)) return
    const direct = track.exec(url.pathname.replace(leadingSlash, ''))
    if (direct) return direct[1]
    if (url.pathname !== '/audio' || url.searchParams.getAll('z').length !== 1) return
    return track.exec(url.searchParams.get('z')?.split('/')[0] ?? '')?.[1]
  } catch {
    return undefined
  }
}
