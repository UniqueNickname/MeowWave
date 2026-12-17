import type { ImportErrorCode, ImportFormat, ImportRow, ImportRowOrigin } from './types'
import { stableHash } from './stable-hash'

export const MAX_IMPORT_BYTES = 4 * 1024 * 1024
export const MAX_IMPORT_ROWS = 5000

const M3U8_SUFFIX = /\.m3u8$/i
const NEWLINE = /\r?\n/
const BACKSLASH = /\\/g
const QUERY_FRAGMENT = /[?#]/
const ARTIST_SEPARATOR = /\s+-\s+/
const PATH_EXTENSION = /\.[A-Z0-9]{1,5}$/i
const WINDOWS_DRIVE = /^[A-Z]:/i
const URI_SCHEME = /^[A-Z][A-Z+.-]*:/i
const ARTIST_LIST_SEPARATOR = /[;|,&/]/
const UNSIGNED_DIGITS = /^\d+$/
const PLAYLIST_SUFFIX = /\.m3u8?$/i
const CSV_SUFFIX = /\.csv$/i
const JSON_SUFFIX = /\.json$/i
const EXTM3U_HEAD = /^#EXTM3U/i
const SPOTIFY_TRACK_URI = /^spotify:track:([A-Z0-9]{22})$/i
const SPOTIFY_TRACK_PATH = /^\/(?:intl-[a-z]{2}\/)?track\/([A-Za-z0-9]{22})\/?$/
const ISRC = /^[A-Z]{2}[A-Z0-9]{3}\d{7}$/

export function spotifyReference(value: string): string | undefined {
  const uriId = SPOTIFY_TRACK_URI.exec(value)?.[1]
  if (uriId) return `spotify:track:${uriId}`
  try {
    const url = new URL(value)
    if (url.origin !== 'https://open.spotify.com' || url.username || url.password) return undefined
    const id = SPOTIFY_TRACK_PATH.exec(url.pathname)?.[1]
    return id ? `spotify:track:${id}` : undefined
  } catch {
    return undefined
  }
}

export interface ParsedEntry {
  title: string
  artists: string[]
  release?: string
  providerRef?: string
  isrc?: string
  versionKind?: string
  durationMs?: number
  source: string
  pathOutsideRoot: boolean
  skipped: boolean
}

export function decodeCollectionText(fileName: string, bytes: Uint8Array): { text: string; encoding: string } | null {
  const strict = M3U8_SUFFIX.test(fileName)
  const head = bytes.slice(0, 3)
  if (!strict && head[0] === 0xFF && head[1] === 0xFE)
    return { text: new TextDecoder('utf-16le').decode(bytes.subarray(2)), encoding: 'utf-16' }
  if (!strict && head[0] === 0xFE && head[1] === 0xFF) {
    const swapped = new Uint8Array(Math.max(0, bytes.length - 2))
    for (let i = 2; i + 1 < bytes.length; i += 2) {
      swapped[i - 2] = bytes[i + 1]
      swapped[i - 1] = bytes[i]
    }
    return { text: new TextDecoder('utf-16le').decode(swapped), encoding: 'utf-16' }
  }
  if (head[0] === 0xEF && head[1] === 0xBB && head[2] === 0xBF)
    return { text: new TextDecoder('utf-8').decode(bytes.subarray(3)), encoding: 'utf-8' }
  try {
    return { text: new TextDecoder('utf-8', { fatal: true }).decode(bytes), encoding: 'utf-8' }
  }
  catch {
    if (strict)
      return null
    return { text: new TextDecoder('windows-1251').decode(bytes), encoding: 'windows-1251' }
  }
}

const EXTINF_PATTERN = /#EXTINF:\s*(-?\d+(?:\.\d+)?)\s*(?:,[^\r\n]*)?/i

function parseExtinfDuration(raw: string): number | undefined {
  const seconds = Number.parseFloat(raw)
  if (!Number.isFinite(seconds) || seconds < 0)
    return undefined
  return Math.round(seconds * 1000)
}

export function baseName(raw: string): string {
  const cleaned = raw.replace(BACKSLASH, '/').split('/').pop() ?? raw
  const withoutQuery = cleaned.split(QUERY_FRAGMENT)[0]
  const dot = withoutQuery.lastIndexOf('.')
  return dot > 0 ? withoutQuery.slice(0, dot) : withoutQuery
}

export function splitTitleArtists(raw: string): { title: string; artists: string[] } {
  const parts = raw.split(ARTIST_SEPARATOR)
  if (parts.length >= 2) {
    const artists = parts.slice(0, -1).map(part => part.trim()).filter(Boolean)
    const title = parts.at(-1)?.trim() ?? ''
    if (title && artists.length > 0)
      return { title, artists }
  }
  return { title: raw.trim(), artists: [] }
}

function looksLikePath(source: string): boolean {
  return PATH_EXTENSION.test(source) && (source.includes('/') || source.includes('\\'))
}

function isAbsoluteLocation(source: string): boolean {
  return source.startsWith('/') || WINDOWS_DRIVE.test(source) || URI_SCHEME.test(source)
}

function pathOutsideRoot(source: string): boolean {
  return source.replace(BACKSLASH, '/').split('/').includes('..')
}

export function parseM3u(text: string): ParsedEntry[] {
  const entries: ParsedEntry[] = []
  let pendingLabel: string | null = null
  let pendingDuration: number | undefined
  const flushPending = () => {
    if (pendingLabel === null)
      return
    const split = splitTitleArtists(pendingLabel)
    entries.push({
      ...split,
      durationMs: pendingDuration,
      source: '',
      pathOutsideRoot: false,
      skipped: !split.title,
    })
    pendingLabel = null
    pendingDuration = undefined
  }
  for (const rawLine of text.split(NEWLINE)) {
    const line = rawLine.trim()
    if (!line)
      continue
    if (line.startsWith('#')) {
      const extinf = EXTINF_PATTERN.exec(line)
      if (extinf) {
        flushPending()
        const comma = line.indexOf(',', line.indexOf('#EXTINF', 1) + 7)
        pendingLabel = comma >= 0 ? line.slice(comma + 1).trim() : ''
        pendingDuration = parseExtinfDuration(extinf[1])
      }
      continue
    }
    const split = pendingLabel !== null && pendingLabel ? splitTitleArtists(pendingLabel) : splitTitleArtists(baseName(line))
    entries.push({
      ...split,
      durationMs: pendingDuration,
      source: line,
      pathOutsideRoot: !isAbsoluteLocation(line) && pathOutsideRoot(line),
      skipped: !split.title,
    })
    pendingLabel = null
    pendingDuration = undefined
  }
  flushPending()
  return entries
}

export function splitCsvLine(line: string): string[] {
  const cells: string[] = []
  let current = ''
  let quoted = false
  for (let i = 0; i < line.length; i++) {
    const char = line[i]
    if (quoted) {
      if (char === '"') {
        if (line[i + 1] === '"') {
          current += '"'
          i++
        }
        else {
          quoted = false
        }
      }
      else {
        current += char
      }
    }
    else if (char === '"') {
      quoted = true
    }
    else if (char === ',') {
      cells.push(current)
      current = ''
    }
    else {
      current += char
    }
  }
  cells.push(current)
  return cells
}

const CSV_HEADER_ALIASES: Record<string, 'title' | 'artists' | 'release' | 'duration_ms' | 'path'> = {
  title: 'title',
  name: 'title',
  artists: 'artists',
  artist: 'artists',
  performer: 'artists',
  release: 'release',
  album: 'release',
  duration_ms: 'duration_ms',
  path: 'path',
  file: 'path',
  filename: 'path',
  provider_ref: 'path',
}

function parseArtistsColumn(raw: string): string[] {
  return raw
    .split(ARTIST_LIST_SEPARATOR)
    .map(part => part.trim())
    .filter(Boolean)
}

export function parseCsv(text: string): { entries: ParsedEntry[]; errorCode?: ImportErrorCode } {
  const lines = text.split(NEWLINE).filter(line => line.trim())
  if (lines.length === 0)
    return { entries: [], errorCode: 'IMPORT_EMPTY' }
  const header = splitCsvLine(lines[0]).map(cell => cell.trim().toLowerCase())
  const columns = header.map(cell => CSV_HEADER_ALIASES[cell])
  if (!columns.includes('title'))
    return { entries: [], errorCode: 'IMPORT_NOT_A_PLAYLIST' }
  const entries: ParsedEntry[] = []
  for (const line of lines.slice(1)) {
    const cells = splitCsvLine(line)
    const cell = (key: 'title' | 'artists' | 'release' | 'duration_ms' | 'path'): string => {
      const index = columns.indexOf(key)
      return index >= 0 && index < cells.length ? cells[index].trim() : ''
    }
    const title = cell('title')
    const path = cell('path')
    if (!title && !path)
      continue
    const rawDuration = cell('duration_ms')
    const duration = UNSIGNED_DIGITS.test(rawDuration) ? Number(rawDuration) : undefined
    entries.push({
      title: title || baseName(path),
      artists: parseArtistsColumn(cell('artists')),
      release: cell('release') || undefined,
      durationMs: duration,
      source: path,
      pathOutsideRoot: path ? pathOutsideRoot(path) : false,
      skipped: !title,
    })
  }
  return { entries }
}

interface JsonRecordShape {
  title?: unknown
  name?: unknown
  artists?: unknown
  artist?: unknown
  release?: unknown
  album?: unknown
  duration_ms?: unknown
  path?: unknown
  provider_ref?: unknown
  trackName?: unknown
  artistName?: unknown
  albumName?: unknown
  trackUri?: unknown
  isrc?: unknown
  version_kind?: unknown
}

export function parseJson(text: string): { entries: ParsedEntry[]; errorCode?: ImportErrorCode } {
  let parsed: unknown
  try {
    parsed = JSON.parse(text)
  }
  catch {
    return { entries: [], errorCode: 'IMPORT_NOT_A_PLAYLIST' }
  }
  const records = Array.isArray(parsed)
    ? parsed
    : parsed && typeof parsed === 'object' && 'tracks' in parsed && Array.isArray(parsed.tracks)
      ? parsed.tracks
      : null
  if (!records)
    return { entries: [], errorCode: 'IMPORT_NOT_A_PLAYLIST' }
  const entries: ParsedEntry[] = []
  for (const item of records) {
    if (item === null || typeof item !== 'object' || Array.isArray(item))
      continue
    const record = item as JsonRecordShape
    const title = typeof record.title === 'string'
      ? record.title.trim()
      : typeof record.name === 'string' ? record.name.trim() : typeof record.trackName === 'string' ? record.trackName.trim() : ''
    const artists = Array.isArray(record.artists)
      ? record.artists.filter((entry): entry is string => typeof entry === 'string').map(entry => entry.trim()).filter(Boolean)
      : typeof record.artist === 'string' ? parseArtistsColumn(record.artist) : typeof record.artistName === 'string' && record.artistName.trim() ? [record.artistName.trim()] : []
    const path = typeof record.path === 'string' ? record.path.trim() : ''
    const uri = typeof record.trackUri === 'string' ? record.trackUri.trim() : typeof record.provider_ref === 'string' ? record.provider_ref.trim() : ''
    const providerRef = spotifyReference(uri)
    const rawIsrc = typeof record.isrc === 'string' ? record.isrc.trim().replaceAll('-', '').toUpperCase() : ''
    const isrc = ISRC.test(rawIsrc) ? rawIsrc : undefined
    const versionKind = typeof record.version_kind === 'string' ? record.version_kind.trim().slice(0, 64) : undefined
    if (!title && !path && !providerRef && !isrc)
      continue
    const duration = typeof record.duration_ms === 'number' && Number.isInteger(record.duration_ms) && record.duration_ms > 0
      ? record.duration_ms
      : undefined
    const release = typeof record.release === 'string'
      ? record.release.trim()
      : typeof record.album === 'string' ? record.album.trim() : typeof record.albumName === 'string' ? record.albumName.trim() : ''
    entries.push({
      title: title || baseName(path),
      artists,
      release: release || undefined,
      providerRef,
      ...(isrc ? { isrc } : {}),
      ...(versionKind ? { versionKind } : {}),
      durationMs: duration,
      source: path,
      pathOutsideRoot: path ? pathOutsideRoot(path) : false,
      skipped: !title && !providerRef && !isrc,
    })
  }
  return { entries }
}

export function detectFormat(fileName: string, text: string): ImportFormat | null {
  if (PLAYLIST_SUFFIX.test(fileName))
    return 'm3u8'
  if (CSV_SUFFIX.test(fileName))
    return 'csv'
  if (JSON_SUFFIX.test(fileName))
    return 'json'
  const first = text.split(NEWLINE).find(line => line.trim()) ?? ''
  if (EXTM3U_HEAD.test(first.trim()))
    return 'm3u8'
  if (text.slice(0, 4096).includes('#EXTINF'))
    return 'm3u8'
  if (first.trim().startsWith('[') || first.trim().startsWith('{'))
    return 'json'
  if (text.includes('\n') && text.split(NEWLINE).length >= 2) {
    const header = splitCsvLine(first)
    if (header.length >= 2 && header.every(cell => CSV_HEADER_ALIASES[cell.trim().toLowerCase()]))
      return 'csv'
  }
  const body = text.split(NEWLINE).map(line => line.trim()).find(line => line && !line.startsWith('#')) ?? ''
  if (looksLikePath(body))
    return 'm3u8'
  return null
}

export interface ParseOutcome {
  format: ImportFormat | null
  entries: ParsedEntry[]
  errorCode?: ImportErrorCode
}

export function parseCollection(fileName: string, text: string): ParseOutcome {
  const format = detectFormat(fileName, text)
  if (format === null)
    return { format: null, entries: [], errorCode: 'IMPORT_NOT_A_PLAYLIST' }
  if (format === 'csv') {
    const { entries, errorCode } = parseCsv(text)
    return { format, entries, errorCode }
  }
  if (format === 'json') {
    const { entries, errorCode } = parseJson(text)
    return { format, entries, errorCode }
  }
  return { format, entries: parseM3u(text) }
}

export function toImportRows(entries: ParsedEntry[], origin: ImportRowOrigin, offset = 0): ImportRow[] {
  const used = new Map<string, number>()
  return entries.map((entry, index) => {
    const base = stableHash(`${entry.providerRef ?? entry.source}\u0000${entry.title}\u0000${entry.artists.join('\u0001')}`)
    const seen = used.get(base) ?? 0
    used.set(base, seen + 1)
    return {
      id: seen === 0 ? base : `${base}-${seen}`,
      position: offset + index,
      origin,
      title: entry.title,
      artists: entry.artists,
      release: entry.release,
      providerRef: entry.providerRef,
      ...(entry.isrc ? { isrc: entry.isrc } : {}),
      ...(entry.versionKind ? { versionKind: entry.versionKind } : {}),
      durationMs: entry.durationMs,
      source: entry.source,
      pathOutsideRoot: entry.pathOutsideRoot,
    }
  })
}
