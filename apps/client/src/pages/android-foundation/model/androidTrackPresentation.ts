import type { AndroidDownloadRow } from '../../../shared/platform'

const formats: Record<string, string> = {
  'audio/flac': 'FLAC',
  'audio/x-flac': 'FLAC',
  'audio/mpeg': 'MP3',
  'audio/mp4': 'M4A',
  'audio/aac': 'AAC',
  'audio/wav': 'WAV',
  'audio/x-wav': 'WAV',
  'audio/ogg': 'OGG',
  'audio/opus': 'Opus',
}

/** A file format is shown only when the device reports a verified ready copy. */
export function readyTrackFormats(rows?: AndroidDownloadRow[]): ReadonlyMap<string, string> {
  const values = rows?.flatMap(row => {
    const format = row.mime ? formats[row.mime] : undefined
    return row.state === 'ready' && format ? [[row.recording_id, format] as const] : []
  })
  return new Map(values ?? [])
}
