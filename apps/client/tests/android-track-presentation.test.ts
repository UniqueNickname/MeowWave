import type { AndroidDownloadRow } from '../src/shared/platform'
import { describe, expect, it } from 'vitest'
import { readyTrackFormats } from '../src/pages/android-foundation/model/androidTrackPresentation'

function row(recording_id: string, state: AndroidDownloadRow['state'], mime: string | null): AndroidDownloadRow {
  return { recording_id, title: 'Test recording', artist: 'Synthetic artist', state, mime, bytes: 42, size: 42, cover: null, error: null }
}

describe('mobile track format tags', () => {
  it('only exposes known formats of ready local copies', () => {
    expect([...readyTrackFormats([
      row('flac','ready','audio/flac'),
      row('mp3','ready','audio/mpeg'),
      row('queued','queued','audio/flac'),
      row('retry','retry','audio/mpeg'),
      row('unknown','ready','application/octet-stream'),
      row('absent','ready',null),
    ])]).toEqual([['flac','FLAC'],['mp3','MP3']])
  })

  it('does not infer a format when the download snapshot is missing', () => {
    expect(readyTrackFormats()).toEqual(new Map())
  })
})
