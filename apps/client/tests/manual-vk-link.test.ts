import { describe, expect, it } from 'vitest'
import { vkAudioId } from '../src/features/manage-downloads/model/vkAudioId'

describe('explicit VK Music URLs', () => {
  it.each([
    'https://vk.com/audio-123_456',
    'https://m.vk.ru/audio-123_456',
    'https://vk.com/audio?z=audio-123_456%2Fplaylist',
  ])('extracts one canonical ID from %s', (url) => {
    expect(vkAudioId(url)).toBe('-123_456')
  })
  it.each([
    'https://vk.com.evil.test/audio-123_456',
    'https://vk.com@evil.test/audio-123_456',
    'http://vk.com/audio-123_456',
    'https://vk.com:444/audio-123_456',
    'https://vk.com/audio?z=audio1_2&z=audio3_4',
    'https://vk.com/audio?z=audio_playlist123_456',
    'https://vk.com/audio-123_0',
    'https://vk.com/audio-123_456/extra',
  ])('rejects invalid URLs: %s', (url) => {
    expect(vkAudioId(url)).toBeUndefined()
  })
})
