import type { PlaybackTrack } from '../src/entities/playback-queue'
import { describe, expect, it } from 'vitest'
import { effectScope, ref } from 'vue'
import { rememberRecent, useRecentPlayback } from '../src/entities/playback-queue/model/useRecentPlayback'

function external(id: string): PlaybackTrack {
  return { kind: 'external', track: { provider: 'youtube', external_id: id, title: id, channel: 'Artist', duration_ms: 180_000 } }
}

describe('recent playback', () => {
  it('keeps at most 20 unique tracks and moves repeat plays to the top', () => {
    let history = rememberRecent([], external('0'))
    for (let index = 1; index < 23; index++) history = rememberRecent(history, external(String(index)))
    expect(history).toHaveLength(20)
    expect(history.at(-1)?.keys).toEqual(['external:youtube:3'])
    history = rememberRecent(history, external('10'))
    expect(history).toHaveLength(20)
    expect(history[0]?.keys).toEqual(['external:youtube:10'])
    expect(history.filter(item => item.keys.includes('external:youtube:10'))).toHaveLength(1)
  })

  it('coalesces a resolved catalogue recording with a known source identity', () => {
    const source = external('1')
    const catalog: PlaybackTrack = { kind: 'catalog', recording: { id: 'recording', title: 'Song', artists: [], version_kind: 'unknown' } }
    const items = rememberRecent(rememberRecent([], source), catalog, ['external:youtube:1'])
    expect(items).toHaveLength(1)
    expect(items[0]?.keys).toContain('catalog:recording')
    expect(rememberRecent(items, source)).toHaveLength(1)
  })

  it('restores persisted history and isolates server/account scopes', () => {
    const profile = ref('recent-test-a')
    const scope = effectScope()
    const history = scope.run(() => useRecentPlayback(() => profile.value))!
    try {
      history.remember(external('1'))
      profile.value = 'recent-test-b'
      expect(history.items.value).toEqual([])
      history.remember(external('2'))
      profile.value = 'recent-test-a'
      expect(history.items.value[0]?.keys).toEqual(['external:youtube:1'])
    } finally {
      scope.stop()
      localStorage.removeItem('meowwave.recent-playback.v1:recent-test-a')
      localStorage.removeItem('meowwave.recent-playback.v1:recent-test-b')
    }
  })
})
