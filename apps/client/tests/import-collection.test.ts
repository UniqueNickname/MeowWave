import type { PickedCollectionFile } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { fileImportItems, useImportCollection } from '../src/features/import-collection'
import { matchKey, normalizeText } from '../src/features/import-collection/model/normalize'
import {
  baseName,
  decodeCollectionText,
  MAX_IMPORT_ROWS,
  parseCollection,
  splitCsvLine,
  splitTitleArtists,
  toImportRows,
} from '../src/features/import-collection/model/parsers'
import { stableHash } from '../src/features/import-collection/model/stable-hash'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => false) }))

function bytesOf(text: string): Uint8Array {
  return new TextEncoder().encode(text)
}

function utf16LeWithBom(text: string): Uint8Array {
  const bytes = [0xFF, 0xFE]
  for (const char of text) {
    const code = char.charCodeAt(0)
    bytes.push(code & 0xFF, code >> 8)
  }
  return new Uint8Array(bytes)
}

function base64Of(bytes: Uint8Array): string {
  let binary = ''
  for (const byte of bytes)
    binary += String.fromCharCode(byte)
  return btoa(binary)
}

beforeEach(() => {
  vi.mocked(invoke).mockReset()
})

describe('encoding detection', () => {
  it('rejects non-UTF-8 bytes in M3U8 files', () => {
    expect(decodeCollectionText('mix.m3u8', new Uint8Array([0xFF, 0xFE, 0x00]))).toBeNull()
  })

  it('decodes UTF-16 LE and BE with a byte-order mark', () => {
    expect(decodeCollectionText('mix.m3u', utf16LeWithBom('#EXTM3U\nSong\n'))).toEqual({
      text: '#EXTM3U\nSong\n',
      encoding: 'utf-16',
    })
    const be = new Uint8Array([0xFE, 0xFF, 0x00, 0x41])
    expect(decodeCollectionText('mix.m3u', be)?.text).toBe('A')
  })

  it('falls back to windows-1251 for non-M3U8 files that are not UTF-8', () => {
    const decoded = decodeCollectionText('mix.m3u', new Uint8Array([0xCF, 0xE5, 0xF1, 0xED, 0xFF]))
    expect(decoded?.encoding).toBe('windows-1251')
    expect(decoded?.text).toBe('Песня')
  })
})

describe('m3U / M3U8 parsing', () => {
  it('pairs EXTINF labels with the following path line', () => {
    const outcome = parseCollection('mix.m3u8', [
      '#EXTM3U',
      '#EXTINF:210,The Beatles - Come Together',
      'music/come_together.flac',
      '#EXTINF:-1,Morcheba - bez dlitelnosti',
      'next.mp3',
    ].join('\n'))
    expect(outcome.errorCode).toBeUndefined()
    expect(outcome.format).toBe('m3u8')
    expect(outcome.entries[0]).toMatchObject({
      title: 'Come Together',
      artists: ['The Beatles'],
      durationMs: 210_000,
      source: 'music/come_together.flac',
    })
    expect(outcome.entries[1]?.durationMs).toBeUndefined()
  })

  it('keeps EXTINF-only neutral exports as titled rows', () => {
    const outcome = parseCollection('export.m3u8', '#EXTM3U\n#EXTINF:180,Морчеба - Дорога\n')
    expect(outcome.entries).toHaveLength(1)
    expect(outcome.entries[0]).toMatchObject({ title: 'Дорога', artists: ['Морчеба'], source: '' })
  })

  it('derives titles from file names without EXTINF and marks parent escapes', () => {
    const outcome = parseCollection('mix.m3u', 'Artist - Song.mp3\n../../secret/other.mp3')
    expect(outcome.entries[0]).toMatchObject({ title: 'Song', artists: ['Artist'], pathOutsideRoot: false })
    expect(outcome.entries[1]).toMatchObject({ title: 'other', pathOutsideRoot: true })
  })
})

describe('cSV parsing', () => {
  it('accepts a title header, honours quoting and rejects missing titles', () => {
    const outcome = parseCollection('mix.csv', [
      'title,artists,release,duration_ms',
      '"One, Two","A; B",Album,240000',
      'Missing duration,Artist,,bad',
    ].join('\n'))
    expect(outcome.errorCode).toBeUndefined()
    expect(outcome.entries[0]).toMatchObject({
      title: 'One, Two',
      artists: ['A', 'B'],
      release: 'Album',
      durationMs: 240_000,
    })
    expect(outcome.entries[1]?.durationMs).toBeUndefined()
  })

  it('rejects tables without a title column', () => {
    expect(parseCollection('mix.csv', 'album,tracks\nx,1').errorCode).toBe('IMPORT_NOT_A_PLAYLIST')
  })

  it('splits quoted cells and unescapes doubled quotes', () => {
    expect(splitCsvLine('"a ""b""",c')).toEqual(['a "b"', 'c'])
  })
})

describe('jSON parsing', () => {
  it('reads arrays with artists arrays and integer millisecond durations', () => {
    const outcome = parseCollection('mix.json', JSON.stringify([
      { title: 'Song', artists: ['A', 'B'], release: 'R', duration_ms: 123456 },
      { title: 'Float', duration_ms: 12.5 },
      { path: 'tracks/only-path.mp3' },
    ]))
    expect(outcome.errorCode).toBeUndefined()
    expect(outcome.entries[0]).toMatchObject({ artists: ['A', 'B'], durationMs: 123_456 })
    expect(outcome.entries[1]?.durationMs).toBeUndefined()
    expect(outcome.entries[2]).toMatchObject({ title: 'only-path', source: 'tracks/only-path.mp3' })
  })

  it('reads Spotify tracks objects and preserves Japanese metadata and URI', () => {
    const outcome = parseCollection('Anime On Replay.json', JSON.stringify({
      tracks: [
        { trackUri: 'spotify:track:1n1y2kFPISpF9WGD3JaFo5', trackName: 'Suzume', artistName: 'RADWIMPS', albumName: 'Suzume (Motion Picture Soundtrack)' },
        { trackUri: 'spotify:track:6KYOlIwDHbrbeBbJEtQ0Fj', trackName: 'オトノケ - Otonoke', artistName: 'Creepy Nuts', albumName: 'オトノケ - Otonoke' },
        { trackUri: 'https://example.test/track', trackName: 'Example', artistName: 'A/B' },
      ],
    }))
    expect(outcome.errorCode).toBeUndefined()
    const rows = toImportRows(outcome.entries, 'file')
    expect(rows[0]).toMatchObject({ title: 'Suzume', artists: ['RADWIMPS'], release: 'Suzume (Motion Picture Soundtrack)', providerRef: 'spotify:track:1n1y2kFPISpF9WGD3JaFo5', source: '' })
    expect(rows[1]).toMatchObject({ title: 'オトノケ - Otonoke', artists: ['Creepy Nuts'] })
    expect(rows[2]?.artists).toEqual(['A/B'])
    expect(rows[2]?.providerRef).toBeUndefined()
    expect(fileImportItems(rows)[0]).toMatchObject({ provider_ref: 'spotify:track:1n1y2kFPISpF9WGD3JaFo5', title: 'Suzume' })
    expect(fileImportItems(rows)[2]).not.toHaveProperty('provider_ref')
  })

  it('normalizes explicit Spotify track URLs and keeps optional ISRC evidence', () => {
    const id = '1n1y2kFPISpF9WGD3JaFo5'
    const outcome = parseCollection('references.json', JSON.stringify([
      { provider_ref: `https://open.spotify.com/intl-de/track/${id}?si=private#fragment` },
      { title: 'Other version', provider_ref: `https://open.spotify.com.evil.test/track/${id}`, isrc: 'us-abc-26-00001', version_kind: 'live' },
      { title: 'Album, not a track', provider_ref: `https://open.spotify.com/album/${id}` },
    ]))
    const items = fileImportItems(toImportRows(outcome.entries, 'file'))
    expect(items[0]).toMatchObject({ provider_ref: `spotify:track:${id}` })
    expect(items[0]).not.toHaveProperty('title')
    expect(items[1]).toMatchObject({ isrc: 'USABC2600001', version_kind: 'live' })
    expect(items[1]).not.toHaveProperty('provider_ref')
    expect(items[2]).not.toHaveProperty('provider_ref')
  })

  it('rejects unsupported objects or unparsable JSON', () => {
    expect(parseCollection('mix.json', '{"a":1}').errorCode).toBe('IMPORT_NOT_A_PLAYLIST')
    expect(parseCollection('mix.json', 'nope').errorCode).toBe('IMPORT_NOT_A_PLAYLIST')
  })
})

describe('detection helpers', () => {
  it('normalizes case, whitespace and diacritics order for matching', () => {
    expect(normalizeText('  The   Beatles\u2005')).toBe('the beatles')
    expect(matchKey('Song', ['B', 'A'])).toBe(matchKey('SONG', ['a', 'b']))
    expect(matchKey('Song', ['A'])).not.toBe(matchKey('Song', ['B']))
  })

  it('splits title and artists on the last separator', () => {
    expect(splitTitleArtists('A - B - Song')).toEqual({ title: 'Song', artists: ['A', 'B'] })
    expect(splitTitleArtists('Song')).toEqual({ title: 'Song', artists: [] })
  })

  it('drops extensions and query parts in base names', () => {
    expect(baseName('a/b/track.flac')).toBe('track')
    expect(baseName('https://x/track.mp3?t=1')).toBe('track')
  })

  it('rejects text that is not a recognizable playlist', () => {
    expect(parseCollection('notes.txt', 'just some words\nmore words').errorCode).toBe('IMPORT_NOT_A_PLAYLIST')
  })
})

describe('stable ids and hashes', () => {
  it('produces stable 16-hex hashes', () => {
    expect(stableHash('abc')).toBe(stableHash('abc'))
    expect(stableHash('abc')).toMatch(/^[0-9a-f]{16}$/)
  })

  it('keeps duplicate lines as separate positions with unique ids', () => {
    const entries = parseCollection('mix.m3u', 'Artist - Song.mp3\nArtist - Song.mp3').entries
    const rows = toImportRows(entries, 'file')
    expect(rows[0]?.id).not.toBe(rows[1]?.id)
    expect(rows[1]?.position).toBe(1)
  })
})

describe('import preview service', () => {
  it('parses a picked file and reports a stable checksum with duplicates', async () => {
    const contents = '#EXTM3U\n#EXTINF:100,A - S\none.mp3\n#EXTINF:100,A - S\none.mp3\n#EXTINF:100,B - S\ntwo.mp3'
    vi.mocked(invoke).mockResolvedValue({
      file_name: 'mix.m3u8',
      contents_base64: base64Of(bytesOf(contents)),
    } satisfies PickedCollectionFile)
    const service = useImportCollection()
    await service.pickFile()
    const preview = service.preview.value
    expect(preview).not.toBeNull()
    expect(preview?.rows).toHaveLength(3)
    expect(preview?.duplicateIds).toEqual([preview?.rows[1]?.id])
    const firstChecksum = preview?.checksum
    service.clear()
    expect(service.preview.value).toBeNull()
    await service.pickFile()
    expect(service.preview.value?.checksum).toBe(firstChecksum)
    expect(invoke).toHaveBeenCalledWith('collection_file_pick')
  })

  it('reads a dropped Spotify playlist locally without native file access', async () => {
    const service = useImportCollection()
    const file = new File([JSON.stringify({ tracks: [{ trackName: 'アイドル', artistName: 'YOASOBI', albumName: 'Example album' }] })], 'Dropped playlist.json', { type: 'application/json' })
    await service.dropFiles([file])
    expect(service.error.value).toBeNull()
    expect(service.preview.value?.fileName).toBe('Dropped playlist.json')
    expect(service.preview.value?.rows[0]).toMatchObject({ title: 'アイドル', artists: ['YOASOBI'], release: 'Example album' })
    expect(invoke).not.toHaveBeenCalled()
  })

  it('rejects multiple dropped files and oversized files without changing the preview', async () => {
    const service = useImportCollection()
    const file = new File(['#EXTM3U\n#EXTINF:100,A - S'], 'mix.m3u8')
    await service.dropFiles([file, file])
    expect(service.error.value).toBe('IMPORT_MULTIPLE_FILES')
    expect(service.preview.value).toBeNull()
    const large = new File([new Uint8Array(4 * 1024 * 1024 + 1)], 'large.json')
    await service.dropFiles([large])
    expect(service.error.value).toBe('IMPORT_FILE_TOO_LARGE')
    expect(service.preview.value).toBeNull()
  })

  it('flags parent escapes as unavailable', () => {
    const service = useImportCollection()
    service.addText('#EXTM3U\n../outside/song.mp3\n')
    expect(service.preview.value?.unavailableIds).toHaveLength(1)
  })

  it('maps oversized native reads to a stable code', async () => {
    vi.mocked(invoke).mockRejectedValue('COLLECTION_FILE_TOO_LARGE')
    const service = useImportCollection()
    await service.pickFile()
    expect(service.error.value).toBe('IMPORT_FILE_TOO_LARGE')
    expect(service.preview.value).toBeNull()
  })

  it('cancels leave the preview untouched and invalid text sets a code', async () => {
    vi.mocked(invoke).mockResolvedValue(null)
    const service = useImportCollection()
    await service.pickFile()
    expect(service.error.value).toBeNull()
    service.addText('plain words only\nnot a playlist')
    expect(service.error.value).toBe('IMPORT_NOT_A_PLAYLIST')
  })

  it('enforces the 5000 row limit across sources', () => {
    const service = useImportCollection()
    const lines = Array.from({ length: MAX_IMPORT_ROWS }, (_, index) => `#EXTINF:100,Artist - Song ${index}`).join('\n')
    service.addText(lines)
    expect(service.preview.value?.rows).toHaveLength(MAX_IMPORT_ROWS)
    service.addText('#EXTINF:100,Artist - One more')
    expect(service.error.value).toBe('IMPORT_TOO_MANY_LINES')
    expect(service.preview.value?.rows).toHaveLength(MAX_IMPORT_ROWS)
  })

  it('removes single rows by id', () => {
    const service = useImportCollection()
    service.addText('dir/a - one.mp3\ndir/b - two.mp3')
    const id = service.preview.value?.rows[0]?.id
    expect(id).toBeDefined()
    service.removeRow(id!)
    expect(service.preview.value?.rows.map(row => row.title)).toEqual(['two'])
  })
})
