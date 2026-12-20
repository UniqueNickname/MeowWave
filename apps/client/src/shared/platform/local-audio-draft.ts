export type LocalAudioDraft =
  | { kind: 'artist' | 'album'; title: string }
  | { kind: 'recording'; title: string; releaseId: string; durationMs: number }

const controls = /\p{Cc}/gu

export function draftTitle(value: unknown) {
  return typeof value === 'string'
    ? [...value.replaceAll(controls, ' ').trim()].slice(0, 300).join('')
    : ''
}
