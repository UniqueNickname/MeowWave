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

  it('projects a stable shuffled round and handles priority, moves and repeats', () => {
    const scope = effectScope()
    try {
      const items = ref(Array.from({ length: 11 }, (_, index) => item(String(index))))
      const sequence = scope.run(() => usePlaybackSequence(() => items.value, () => 0.2))!
      sequence.start('0')
      sequence.markPlayed('0')
      sequence.toggleShuffle()
      const projected = () => sequence.displayItems.value.map(entry => entry.id)
      const nextId = () => sequence.nextItem.value?.id
      const initial = projected()
      expect(initial[0]).toBe('0')
      expect(projected()).toEqual(initial)
      expect(projected()).not.toEqual(items.value.map(entry => entry.id))
      sequence.move(initial[2]!, -1)
      expect(sequence.nextItem.value?.id).toBe(initial[2])
      sequence.prioritize(initial[3]!)
      expect(sequence.nextItem.value?.id).toBe(initial[3])
      const expected = projected().slice(1)
      const actual = []
      while (sequence.nextItem.value) {
        const next = sequence.nextItem.value.id
        actual.push(next)
        sequence.select(next)
        sequence.markPlayed(next)
      }
      expect(actual).toEqual(expected)
      expect(new Set(actual).size).toBe(10)
      sequence.cycleRepeat()
      expect(projected()[0]).toBe(sequence.currentId.value)
      expect(projected()[1]).toBe(nextId())
      sequence.cycleRepeat()
      expect(sequence.repeat.value).toBe('one')
      expect(sequence.nextItem.value).toBeUndefined()
      sequence.toggleShuffle()
      expect(projected()).toEqual(items.value.map(entry => entry.id))
    } finally {
      scope.stop()
    }
  })

  it('removes failed entries from the effective order without changing stored rows', () => {
    const scope = effectScope()
    try {
      const items = ref([item('a'), item('b'), item('c')])
      const sequence = scope.run(() => usePlaybackSequence(() => items.value))!
      sequence.start('a')
      sequence.select('b')
      sequence.skip('b')
      expect(sequence.nextItem.value?.id).toBe('c')
      expect(sequence.previousItem.value?.id).toBe('a')
      expect(sequence.displayItems.value.map(entry => entry.id)).toEqual(['a', 'c'])
      expect(items.value.map(entry => entry.id)).toEqual(['a', 'b', 'c'])
      sequence.start('b')
      expect(sequence.displayItems.value.map(entry => entry.id)).toEqual(['a', 'b', 'c'])
    } finally {
      scope.stop()
    }
  })
})
