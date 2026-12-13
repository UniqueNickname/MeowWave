import { describe, expect, it } from 'vitest'
import { homeGreetingKey } from '../src/pages/workspace/model/homeGreeting'

describe('home greeting', () => {
  it.each([
    [0, 'homeGoodNight'],
    [4, 'homeGoodNight'],
    [5, 'homeGoodMorning'],
    [11, 'homeGoodMorning'],
    [12, 'homeGoodAfternoon'],
    [17, 'homeGoodAfternoon'],
    [18, 'homeGoodEvening'],
    [22, 'homeGoodEvening'],
    [23, 'homeGoodNight'],
  ] as const)('uses the local hour %i', (hour, expected) => {
    expect(homeGreetingKey(new Date(2026, 11, 13, hour))).toBe(expected)
  })
})
