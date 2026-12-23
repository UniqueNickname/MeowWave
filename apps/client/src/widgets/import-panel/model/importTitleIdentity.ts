// Only promotional programme names may be removed. Edition labels remain
// part of the identity evidence checked by the caller.
const programmePrefixes = ['op theme to ', 'op theme for ', 'op theme from ', 'ed theme to ', 'ed theme for ', 'ed theme from ', 'opening theme ', 'ending theme ', 'theme song to ', 'theme song for ', 'theme song from ']
const trailingDash = /[-–—]$/u
const nonAlphanumeric = /[^\p{L}\p{N}]/gu
const eastAsian = /[\u3040-\u30FF\u3400-\u9FFF]/u
const spotifyUri = /^spotify:track:[A-Z0-9]{22}$/i

export function spotifyPrimaryCredit(item: { provider_ref?: string | null; artists?: string[] }) {
  return item.artists?.length === 1 && spotifyUri.test(item.provider_ref ?? '')
}

function keys(value: string) {
  let normalized = value.normalize('NFKC').toLowerCase().trim()
  const open = normalized.lastIndexOf('(')
  if (open >= 0 && normalized.endsWith(')') && programmePrefixes.some(prefix => normalized.slice(open + 1, -1).startsWith(prefix)))
    normalized = normalized.slice(0, open).trimEnd().replace(trailingDash, '').trimEnd()
  const compact = (text: string) => text.replace(nonAlphanumeric, '')
  const result = [compact(normalized)]
  const parts = normalized.split(' - ')
  if (parts.length === 2 && eastAsian.test(parts[0]!) !== eastAsian.test(parts[1]!))
    result.push(...parts.map(compact))
  return result.filter(Boolean)
}

export function playlistTitleMatches(left: string, right: string) {
  const candidates = keys(right)
  return keys(left).some(key => candidates.includes(key))
}
