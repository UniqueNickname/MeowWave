import type { Messages } from '../src/shared/i18n'
import type { RecommendationCollection } from '../src/shared/platform/recommendations'
import { describe, expect, it } from 'vitest'
import { acousticPresentation } from '../src/features/recommendations/model/acousticPresentation'

function translate(key: keyof Messages, vars?: Record<string, string | number>) {
  return vars ? `${key}:${Object.values(vars).join('|')}` : key
}

function mix(title_vars: Record<string, unknown>): RecommendationCollection {
  return { id: 'preview', kind: 'acoustic', slot: '2026-12-18', state: 'partial', published_at: '2026-12-18T05:15:00Z', config_version: 'fixture', title_vars }
}

describe('sound mix presentation', () => {
  it('uses a known label and the pinned names across all views', () => {
    expect(acousticPresentation(translate, mix({
      title_key: 'thematic.japanese_rock', preview_artists: ['First', 'Second', 'Third'], more_artists: true, mix_number: 5,
    }))).toEqual({
      title: 'recommendationAcousticTheme:thematicJapaneseRock',
      artistPreview: 'recommendationMixArtists:First, Second, Third',
    })
  })

  it('prefers a real credited artist and filters invalid or duplicate pinned names', () => {
    expect(acousticPresentation(translate, mix({
      title_key: '__proto__', preview_artists: [null, ' Alt ', 'ALT'],
    }))).toEqual({ title: 'recommendationAcousticArtist:Alt', artistPreview: 'Alt' })
  })

  it('keeps older incomplete snapshots navigable without making up a theme', () => {
    expect(acousticPresentation(translate, mix({ mix_number: 2, title_key: 'thematic.not_registered' })))
      .toEqual({ title: 'recommendationAcousticMix:2', artistPreview: '' })
  })
})
