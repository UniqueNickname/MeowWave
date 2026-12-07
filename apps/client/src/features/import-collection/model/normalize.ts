const WHITESPACE_RUN = /\s+/g

export function normalizeText(value: string): string {
  return value.normalize('NFC').toLowerCase().replace(WHITESPACE_RUN, ' ').trim()
}

export function matchKey(title: string, artists: string[]): string {
  const keys = artists.map(normalizeText).filter(Boolean).sort()
  return `${normalizeText(title)}\u0000${keys.join('\u0001')}`
}
