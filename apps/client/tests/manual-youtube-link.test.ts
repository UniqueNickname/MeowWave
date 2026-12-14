import { describe, expect, it } from 'vitest'
import { youtubeVideoId } from '../src/features/manage-downloads/model/youtubeVideoId'

describe('manual YouTube links', () => {
  it.each([
    'https://www.youtube.com/watch?v=abcdefghijk',
    'https://music.youtube.com/watch?v=abcdefghijk&list=PL123',
    'https://youtu.be/abcdefghijk?si=example',
    'https://www.youtube.com/shorts/abcdefghijk',
    'https://m.youtube.com/watch?v=abcdefghijk',
  ])('accepts a single video from %s', url => {
    expect(youtubeVideoId(url)).toBe('abcdefghijk')
  })

  it.each([
    'https://www.youtube.com.evil.test/watch?v=abcdefghijk',
    'https://youtube.com@evil.test/watch?v=abcdefghijk',
    'https://evil.test/?v=abcdefghijk',
    'http://youtube.com/watch?v=abcdefghijk',
    'https://youtube.com:444/watch?v=abcdefghijk',
    'https://youtube.com/playlist?list=PL123',
    'https://youtube.com/watch?v=abcdefghijk&v=12345678901',
    'https://youtu.be/abcdefghijk/extra',
    'https://youtu.be/too-short',
    'file:///abcdefghijk',
  ])('rejects invalid or ambiguous inputs: %s', url => {
    expect(youtubeVideoId(url)).toBeUndefined()
  })
})
