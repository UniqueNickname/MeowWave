// @vitest-environment node

import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { compile } from 'sass'
import { describe, expect, it } from 'vitest'
import { themeOptions } from '../src/shared/theme'

const baseStyles = readFileSync(new URL('../src/shared/theme/tokens.css', import.meta.url), 'utf8')
const styles = compile(fileURLToPath(new URL('../src/shared/theme/editions.scss', import.meta.url))).css
const editions = Object.keys(themeOptions)
const paletteTokens = [
  'background', 'surface', 'elevated', 'field', 'hover', 'selected', 'border', 'panel-border',
  'text-primary', 'text-secondary', 'text-muted', 'accent', 'on-accent', 'focus', 'error',
  'primary-start', 'primary-end',
]
const hexColor = /^#[a-f\d]{3}(?:[a-f\d]{3})?$/i
const colorDeclarations = /--color-([\w-]+):\s*(#[\da-f]+);/gi

function luminance(hex) {
  const raw = hex.slice(1)
  const rgb = raw.length === 3 ? Array.from(raw, (digit) => digit.repeat(2)).join('') : raw
  const [red, green, blue] = [0, 2, 4].map((index) => {
    const channel = Number.parseInt(rgb.slice(index, index + 2), 16) / 255
    return channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4
  })
  return red * 0.2126 + green * 0.7152 + blue * 0.0722
}

function contrast(first, second) {
  const a = luminance(first)
  const b = luminance(second)
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05)
}

describe('reference palettes', () => {
  it('uses the Penpot Ambient Glass palette and bundled background', () => {
    const block = styles.split('[data-theme=dark] {')[1]?.split('}')[0] ?? ''
    const palette = Object.fromEntries(Array.from(block.matchAll(colorDeclarations), ([, token, value]) => [token, value]))
    expect(palette).toMatchObject({
      background: '#090d21', surface: '#1b2341', elevated: '#313858',
      border: '#47516c', 'text-primary': '#fbfcff',
      'text-secondary': '#cdd5f0', 'text-muted': '#a9b4d6',
      accent: '#a8f2ff', 'on-accent': '#101733', depth: '#231f47',
      iris: '#c4b6ff', rose: '#fc90b5',
      'primary-start': '#fbfdff', 'primary-end': '#b8f2ff',
    })
    expect(block).toContain('--glass-fill: linear-gradient')
    expect(block).toContain('ambient-aurora.png')
    expect(block).toContain('--fill-panel: var(--glass-fill);')
  })

  it('retains semantic workspace tokens for future palettes', () => {
    const names = ['workspace-surface', 'workspace-gap', 'workspace-panel-radius',
      'panel-border-width', 'panel-divider-width', 'button-border-color', 'panel-shadow',
      'fill-shell', 'fill-panel', 'fill-canvas', 'fill-workspace-header']
    for (const name of names) {
      expect(baseStyles, name).toContain(`--${name}:`)
      expect(styles, name).toContain(`--${name}:`)
    }
  })

  it('builds Dark only, regardless of the system preference', () => {
    expect(editions).toEqual(['dark'])
    for (const id of ['light', 'system', 'crimson-tide', 'lacquer', 'eclipse', 'manga', 'vinyl', 'redline', 'popprint', 'total-black', 'persona-5-royal', 'persona-3-reload']) {
      expect(Object.keys(themeOptions)).not.toContain(id)
      expect(styles + baseStyles).not.toContain(`[data-theme=${id}]`)
    }
    expect(styles).not.toContain('prefers-color-scheme')
  })

  it('hides scrollbar chrome globally without disabling overflow', () => {
    const scrollbarStyles = compile(fileURLToPath(new URL('../src/shared/styles/scrollbars.scss', import.meta.url))).css
    expect(scrollbarStyles).toMatch(/scrollbar-width:\s*none;/)
    expect(scrollbarStyles).toMatch(/::-webkit-scrollbar\s*\{\s*display:\s*none;/)
    expect(scrollbarStyles).not.toMatch(/overflow(?:-[xy])?:/)
  })

  it.each(editions)('%s supplies readable semantic colors', (id) => {
    // Typography and palette declarations may occupy separate rules for the same theme.
    const blocks = styles.split(`[data-theme=${id}] {`).slice(1).map(block => block.split('}')[0])
    const palette = Object.fromEntries(blocks.flatMap(block => Array.from(block.matchAll(colorDeclarations), ([, token, value]) => [token, value])))
    for (const token of paletteTokens)
      expect(palette[token] ?? '', token).toMatch(hexColor)
    for (const surface of ['background', 'surface', 'elevated', 'field', 'selected']) {
      for (const foreground of ['text-primary', 'text-secondary', 'text-muted', 'accent'])
        expect(contrast(palette[foreground], palette[surface]), `${foreground} on ${surface}`).toBeGreaterThanOrEqual(4.5)
    }
    for (const fill of ['primary-start', 'primary-end'])
      expect(contrast(palette['on-accent'], palette[fill]), fill).toBeGreaterThanOrEqual(4.5)
    expect(contrast(palette.focus, palette.field), 'focus on field').toBeGreaterThanOrEqual(3)
  })
})
