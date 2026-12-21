import type { LyricsQuery } from './types'

export const automaticVariant = 'automatic'
const prefix = 'meowwave.lyrics.preference.'
const maxEntries = 256
const validId = /^(?:lrclib|lrc_red|local_alignment):[\da-f]{64}$/

export function preferenceKey(query?: LyricsQuery) {
  if (!query?.recording_id && !query?.preference_id) return undefined
  return JSON.stringify([
    query.recording_id ? 'catalog' : 'discovery',
    query.recording_id ?? query.preference_id,
    query.version_kind ?? 'unknown',
  ])
}

function read(profile: string) {
  const items = new Map<string, string>()
  if (!profile) return items
  try {
    const raw = localStorage.getItem(prefix + profile)
    if (!raw || raw.length > 100_000) return items
    const rows: unknown = JSON.parse(raw)
    if (!Array.isArray(rows)) return items
    for (const row of rows.slice(-maxEntries)) {
      if (Array.isArray(row) && typeof row[0] === 'string' && row[0].length < 256
        && typeof row[1] === 'string' && validId.test(row[1])) items.set(row[0], row[1])
    }
  } catch {
    // Optional local preference, never a condition for playback.
  }
  return items
}

export function readLyricsPreference(profile: string, key?: string) {
  return key ? read(profile).get(key) : undefined
}

export function saveLyricsPreference(profile: string, key: string | undefined, variant: string) {
  if (!profile || !key || key.length >= 256 || (variant !== automaticVariant && !validId.test(variant))) return
  const items = read(profile)
  items.delete(key)
  if (variant !== automaticVariant) items.set(key, variant)
  try {
    if (items.size) localStorage.setItem(prefix + profile, JSON.stringify([...items].slice(-maxEntries)))
    else localStorage.removeItem(prefix + profile)
  } catch {
    // The current selection remains active in memory.
  }
}
