// @vitest-environment node

import { readdirSync, readFileSync } from 'node:fs'
import { join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { compileString } from 'sass'
import stylelint from 'stylelint'
import { describe, expect, it } from 'vitest'

const sourceRoot = fileURLToPath(new URL('../src/', import.meta.url))
const stylesRoot = join(sourceRoot, 'shared', 'styles')
const typographyFile = join(stylesRoot, '_typography.scss')
const sourceExtension = /\.(?:vue|scss|css|ts|tsx|js|jsx|html)$/
const typographyProperty = /(?:^|[;{\s"'\x60])(?:font(?:-[\w-]+)?|line-height|letter-spacing|word-spacing|text-transform|text-decoration(?:-[\w-]+)?|text-align|text-indent|text-shadow|text-rendering|--(?:font|heading|text-style)-[\w-]+)\s*:/gm
const inlineTypography = /\b(?:fontSize|fontFamily|fontWeight|fontStyle|fontVariantNumeric|lineHeight|letterSpacing|wordSpacing|textTransform|textDecoration|textAlign|textIndent|textShadow|textRendering)\s*:/g

describe('shared typography', () => {
  it('keeps declarations and inline styles in the single typography source', () => {
    const violations = []
    for (const entry of readdirSync(sourceRoot, { recursive: true, withFileTypes: true })) {
      if (!entry.isFile() || !sourceExtension.test(entry.name)) continue
      const path = join(entry.parentPath, entry.name)
      if (path === typographyFile) continue
      const source = readFileSync(path, 'utf8')
      for (const match of [...source.matchAll(typographyProperty), ...source.matchAll(inlineTypography)]) {
        const line = source.slice(0, match.index).split('\n').length
        violations.push(`${relative(sourceRoot, path)}:${line}: ${match[0].trim()}`)
      }
    }
    expect(violations).toEqual([])
  })

  it('lints forbidden typography in Vue inline styles and SCSS blocks', async () => {
    const code = [
      '<template>',
      '  <div style="font-size: 16px">Text</div>',
      '</template>',
      '<style module lang="scss">',
      '.item {',
      '  font-size: 16px;',
      '}',
      '</style>',
    ].join('\n')
    const result = await stylelint.lint({ code, codeFilename: join(sourceRoot, 'lint-security-fixture.vue') })
    expect(result.results.flatMap(file => file.warnings.map(({ rule, line, column }) => ({ rule, line, column })))).toEqual([
      { rule: 'property-disallowed-list', line: 2, column: 15 },
      { rule: 'property-disallowed-list', line: 6, column: 3 },
    ])
  })

  it('compiles shared text roles and preserves responsive display typography', () => {
    const css = compileString(`
      @use 'typography' as type;
      .caption { @include type.text-style(compact); }
      .body { @include type.text-style(body); }
      .section { @include type.text-heading(section); }
      .collection { @include type.text-collection-title; }
      .lyrics { @include type.text-style(lyrics); }
      .number { @include type.text-tabular; }
    `, { loadPaths: [stylesRoot] }).css
    expect(css).toMatch(/\.caption\s*\{[^}]*font-size: 0\.8125rem;[^}]*line-height: 1\.3846;/)
    expect(css).toMatch(/\.body\s*\{[^}]*font-size: 0\.9375rem;[^}]*line-height: 1\.4667;/)
    expect(css).toMatch(/\.section\s*\{[^}]*font-family: var\(--font-display\);/)
    expect(css).toMatch(/\.collection\s*\{[^}]*font-size: clamp\(/)
    expect(css).toMatch(/\.lyrics\s*\{[^}]*line-height: 1\.6;/)
    expect(css).toMatch(/\.number\s*\{[^}]*font-variant-numeric: tabular-nums;/)
  })

  it('scopes the legacy WebView font fallback to its opt-in shell', () => {
    const css = compileString(`
      @use 'typography' as type;
      @include type.global-typography;
      .android-shell { @include type.text-legacy-webview-fallback; }
    `, { loadPaths: [stylesRoot] }).css
    const fallback = '@supports not (height: 100dvh)'
    expect(css.indexOf(fallback)).toBeGreaterThan(0)
    expect(css.slice(0, css.indexOf(fallback))).not.toContain('system-ui')
    expect(css.slice(css.indexOf(fallback))).toMatch(
      /\.android-shell\s*\{[^}]*--font-ui: system-ui, sans-serif;[^}]*--font-display: system-ui, sans-serif;[^}]*font-family: var\(--font-ui\);/,
    )
  })

  it('rejects unknown typography roles', () => {
    expect(() => compileString(
      "@use 'typography' as type; .invalid { @include type.text-style(unknown); }",
      { loadPaths: [stylesRoot] },
    )).toThrow('Unknown typography role')
  })
})
