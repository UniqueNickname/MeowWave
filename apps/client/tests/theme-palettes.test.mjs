// @vitest-environment node

import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { compile } from 'sass'
import { describe, expect, it } from 'vitest'
import { themeOptions } from '../src/shared/theme'

const baseStyles = readFileSync(new URL('../src/shared/theme/tokens.css', import.meta.url), 'utf8')
const styles = compile(fileURLToPath(new URL('../src/shared/theme/editions.scss', import.meta.url))).css
const editions = Object.keys(themeOptions).filter((theme) => !['light', 'system'].includes(theme))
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
  it('keeps Dark truly black without decorative background fills', () => {
    const block = styles.split('[data-theme=dark] {')[1]?.split('}')[0] ?? ''
    expect(block).toMatch(/--color-background:\s*#(?:000000|000);/i)
    expect(block).toMatch(/--fill-atmosphere:\s*none;/)
    expect(block).toContain('--shadow-accent: none;')
  })

  it('uses white accents and black foregrounds on primary actions in Dark', () => {
    const block = styles.split('[data-theme=dark] {')[1]?.split('}')[0] ?? ''
    const palette = Object.fromEntries(Array.from(block.matchAll(colorDeclarations), ([, token, value]) => [token, value]))
    for (const token of ['accent', 'focus', 'primary-start', 'primary-end'])
      expect(luminance(palette[token]), token).toBe(1)
    expect(luminance(palette['on-accent'])).toBe(0)
  })

  it('shares one seamless workspace except Pop Print, including both System schemes', () => {
    const tokens = {
      'workspace-surface': 'var(--color-background)',
      'workspace-gap': '0',
      'workspace-panel-radius': '0',
      'panel-border-width': '0',
      'panel-divider-width': '0',
      'button-border-color': 'transparent',
      'panel-shadow': 'none',
      'fill-shell': 'none',
      'fill-panel': 'none',
      'fill-canvas': 'none',
      'fill-workspace-header': 'none',
    }
    const seamlessStyles = styles.replace(/:root\[data-theme=popprint\] \{[^}]*\}/g, '')
    for (const [name, value] of Object.entries(tokens)) {
      const declarations = Array.from(baseStyles.matchAll(new RegExp(`--${name}:\\s*([^;]+);`, 'g')), match => match[1].trim())
      expect(declarations, name).toEqual([value])
      expect(seamlessStyles, name).not.toContain(`--${name}:`)
    }
    expect(baseStyles).toMatch(/--border-width:\s*1px;/)
    expect(styles).not.toMatch(/--library-[\w-]+:/)
  })

  it('preserves the original framed Pop Print layout', () => {
    const blocks = styles.split('[data-theme=popprint] {').slice(1).map(block => block.split('}')[0])
    const palette = blocks.join('\n')
    const tokens = {
      'workspace-surface': 'initial',
      'workspace-panel-radius': 'initial',
      'button-border-color': 'initial',
      'workspace-gap': 'var(--space-sm)',
      'panel-border-width': 'var(--border-width)',
      'panel-divider-width': '1px',
      'border-width': '2px',
      'radius-panel': '0.38rem',
      'panel-shadow': '2px 2px #171616',
    }
    for (const [name, value] of Object.entries(tokens))
      expect(palette, name).toContain(`--${name}: ${value};`)
    for (const name of ['shell', 'panel', 'canvas', 'workspace-header'])
      expect(palette, name).toMatch(new RegExp(`--fill-${name}: (?:repeating-)?linear-gradient\\(`))
  })

  it('does not emit styles for removed Persona editions', () => {
    for (const id of ['persona-5-royal', 'persona-3-reload']) {
      expect(Object.keys(themeOptions)).not.toContain(id)
      expect(styles).not.toContain(`[data-theme=${id}]`)
    }
  })

  it('uses the same dark palette in System mode', () => {
    const dark = styles.split('[data-theme=dark] {')[1]?.split('}')[0] ?? ''
    const system = styles.split('[data-theme=system] {')[1]?.split('}')[0] ?? ''
    expect(styles).toContain('@media (prefers-color-scheme: dark)')
    const declarations = block => block.trim().split('\n').map(line => line.trim())
    expect(declarations(system)).toEqual(declarations(dark))
    expect(styles).not.toContain('[data-theme=total-black]')
  })

  it('hides scrollbar chrome globally without disabling overflow', () => {
    const scrollbarStyles = compile(fileURLToPath(new URL('../src/shared/styles/scrollbars.scss', import.meta.url))).css
    expect(scrollbarStyles).toMatch(/scrollbar-width:\s*none;/)
    expect(scrollbarStyles).toMatch(/::-webkit-scrollbar\s*\{\s*display:\s*none;/)
    expect(scrollbarStyles).not.toMatch(/overflow(?:-[xy])?:/)
  })

  it('keeps Light and System light readable on the seamless background', () => {
    const palette = Object.fromEntries(Array.from(baseStyles.matchAll(colorDeclarations), ([, token, value]) => [token, value]))
    for (const foreground of ['text-primary', 'text-secondary', 'text-muted', 'accent'])
      expect(contrast(palette[foreground], palette.background), foreground).toBeGreaterThanOrEqual(4.5)
    expect(contrast(palette.focus, palette.field)).toBeGreaterThanOrEqual(3)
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
