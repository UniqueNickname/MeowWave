import type { DownloadFileDetails } from '../src/shared/platform/downloads'
import { describe, expect, it } from 'vitest'
import { downloadAudioQuality } from '../src/features/manage-downloads/model/downloadAudioQuality'

const file = (container: string, codec: string, bitrate: number | null): NonNullable<DownloadFileDetails['audio']> => ({
  container, codec, bitrate, sample_rate: 44_100,
})

describe('download audio quality', () => {
  it('shows measured bitrate without assuming a standard quality tier', () => {
    expect(downloadAudioQuality(file('mp3', 'mp3', 128_000))).toEqual({ format: 'MP3', kbps: 128 })
    expect(downloadAudioQuality(file('mp3', 'mp3', 320_000))).toEqual({ format: 'MP3', kbps: 320 })
    expect(downloadAudioQuality(file('mp3', 'mp3', 163_602))).toEqual({ format: 'MP3', kbps: 164 })
    expect(downloadAudioQuality(file('m4a', 'aac', 255_515))).toEqual({ format: 'AAC', kbps: 256 })
    expect(downloadAudioQuality(file('ogg', 'opus', 71_000))).toEqual({ format: 'OPUS', kbps: 71 })
  })

  it('uses the lossless format regardless of a variable or missing bitrate', () => {
    expect(downloadAudioQuality(file('flac', 'flac', 891_000))).toEqual({ format: 'FLAC' })
    expect(downloadAudioQuality(file('m4a', 'alac', null))).toEqual({ format: 'ALAC' })
    expect(downloadAudioQuality(file('wav', 'pcm_s16le', 1_411_200))).toEqual({ format: 'WAV' })
  })

  it('keeps the status icon when a local measurement is missing or invalid', () => {
    for (const audio of [
      null,
      undefined,
      file('mp3', 'mp3', null),
      file('mp3', 'mp3', Number.NaN),
      file('mp3', 'mp3', -1),
      file('mp3', 'mp3', 1_000_000),
      file('flac', 'mp3', 128_000),
      file('unknown', 'unknown', 128_000),
    ]) expect(downloadAudioQuality(audio)).toBeUndefined()
  })
})
