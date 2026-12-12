import type { RecommendationStation } from '../src/shared/platform/recommendations'
import { describe, expect, it } from 'vitest'
import { interleaveRadioStations } from '../src/features/recommendations/model/homeStations'

function station(seed_kind: RecommendationStation['seed_kind'], seed_id: string, title = seed_id): RecommendationStation {
  return { id: `${seed_kind}-${seed_id}`, seed_kind, seed_id, title, source: 'daily', updated_at: '2026-12-13T00:00:00Z' }
}

describe('home radio stations', () => {
  it('alternates types while preserving the order within each type', () => {
    const artists = [station('artist', 'a'), station('artist', 'b')]
    const recordings = [station('recording', 'c'), station('recording', 'd')]
    expect(interleaveRadioStations([...artists, ...recordings])).toEqual([recordings[0], artists[0], recordings[1], artists[1]])
  })

  it('keeps at most five stations of each kind and handles an unbalanced feed', () => {
    const artists = Array.from({ length: 8 }, (_, index) => station('artist', String(index)))
    const recording = station('recording', 'r')
    expect(interleaveRadioStations([...artists, recording])).toEqual([recording, ...artists.slice(0, 5)])
    expect(interleaveRadioStations([])).toEqual([])
  })

  it('deduplicates by stable seed identity, not station ID, and skips untitled entries', () => {
    const artist = station('artist', 'same')
    const recording = station('recording', 'same')
    expect(interleaveRadioStations([artist, { ...artist, id: 'another' }, recording, station('artist', 'missing', '')])).toEqual([recording, artist])
  })
})
