import type { DownloadFileDetails } from '../../../shared/platform/downloads'

/** Only display measured information from the verified local copy. */
export function downloadAudioQuality(audio: DownloadFileDetails['audio'] | undefined) {
  if (!audio) return undefined
  const { codec, container, bitrate } = audio
  if ((container === 'flac' || container === 'm4a') && codec === 'flac') return { format: 'FLAC' }
  if (container === 'wav' && (codec === 'pcm' || codec.startsWith('pcm_'))) return { format: 'WAV' }
  if (container === 'm4a' && codec === 'alac') return { format: 'ALAC' }

  const format = (container === 'mp3' || container === 'm4a') && codec === 'mp3' ? 'MP3'
    : (container === 'aac' || container === 'm4a') && codec === 'aac' ? 'AAC'
      : container === 'ogg' && codec === 'opus' ? 'OPUS'
        : container === 'ogg' && codec === 'vorbis' ? 'OGG'
          : undefined
  if (!format || typeof bitrate !== 'number' || !Number.isFinite(bitrate)) return undefined
  const kbps = Math.round(bitrate / 1000)
  return kbps > 0 && kbps <= 999 ? { format, kbps } : undefined
}
