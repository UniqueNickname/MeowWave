import type { QueueItem } from '../src/entities/playback-queue'
import { describe, expect, it } from 'vitest'
import { effectScope, ref } from 'vue'
import { usePlaybackSequence } from '../src/entities/playback-queue'

function item(id: string): QueueItem {
  return { id, recording: { id: 'recording', title: id, artists: [], version_kind: 'original' } }
}

describe('session playback ordering', () => {
  it('uses queue item IDs even for repeated copies of one recording', () => {
    const scope = effectScope()
    try {
      const items = ref([item('a'), item('b'), item('c')])
      const sequence = scope.run(() => usePlaybackSequence(() => items.value))!
      expect(sequence.nextItem.value?.id).toBe('a')
      sequence.select('a')
      expect(sequence.nextItem.value?.id).toBe('b')
      expect(sequence.previousItem.value).toBeUndefined()
      sequence.select('b')
      expect(sequence.previousItem.value?.id).toBe('a')
      expect(sequence.nextItem.value?.id).toBe('c')
      sequence.select('c')
      expect(sequence.nextItem.value).toBeUndefined()
      sequence.cycleRepeat()
      expect(sequence.repeat.value).toBe('all')
      expect(sequence.nextItem.value?.id).toBe('a')
      sequence.cycleRepeat()
      expect(sequence.repeat.value).toBe('one')
      expect(sequence.nextItem.value).toBeUndefined()
      sequence.cycleRepeat()
      expect(sequence.repeat.value).toBe('off')
    } finally {
      scope.stop()
    }
  })

  it('keeps shuffled order stable while adding and removing queue entries', () => {
    const scope = effectScope()
    try {
      const items = ref([item('a'), item('b'), item('c')])
      const sequence = scope.run(() => usePlaybackSequence(() => items.value))!
      sequence.select('a')
      sequence.toggleShuffle()
      const next = sequence.nextItem.value!.id
      items.value = [...items.value, item('d')]
      expect(sequence.nextItem.value?.id).toBe(next)
      sequence.select(next)
      const second = sequence.nextItem.value!.id
      expect(second).not.toBe(next)
      expect(second).not.toBe('a')
      items.value = items.value.filter(item => item.id !== second)
      expect(sequence.nextItem.value?.id).toBe('d')
      sequence.select('d')
      expect(sequence.nextItem.value).toBeUndefined()
      sequence.toggleShuffle()
      expect(sequence.shuffle.value).toBe(false)
    } finally {
      scope.stop()
    }
  })
})
