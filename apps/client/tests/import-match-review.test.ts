import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createApp } from 'vue'
import { createAppI18n } from '../src/shared/i18n'
import ImportConfirmation from '../src/widgets/import-panel/ui/ImportConfirmation.vue'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it('compares existing recordings and never creates missing catalog entries', async () => {
  const items = [
    { line_id: 'review', title: 'HUGs', artists: ['Paledusk'] },
    { line_id: 'missing', title: 'Missing song', artists: ['Artist'] },
    { line_id: 'exact', title: 'Exact song', artists: ['Artist'] },
  ]
  const candidate = (id: string, album: string, duration_ms: number) => ({
    id, title: 'HUGs', artists: [{ id: 'artist', name: 'Paledusk' }],
    version_kind: 'original', duration_ms, metadata: { album_title: album, revision: 1, status: 'catalog' },
  })
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'import_preview') return {
      preview: {
        id: 'preview',
        counts: { exact: 1, probable: 1, unmatched: 1, duplicate: 0, unavailable: 0 },
        items: [
          { line_id: 'review', state: 'probable', payload: items[0], candidates: [candidate('one', 'Album A', 204000), candidate('two', 'Album B', 206000)] },
          { line_id: 'missing', state: 'unmatched', payload: items[1], candidates: [] },
          { line_id: 'exact', state: 'exact', payload: items[2], candidates: [] },
        ],
      },
    }
    if (command === 'download_list') return [{ recording_id: 'two' }]
    if (command === 'import_confirm') return { imported: [], unresolved: ['missing'] }
    return null
  })
  const host = document.createElement('div')
  document.body.append(host)
  const app = createApp(ImportConfirmation, { source: 'json', items, initialTitle: 'Playlist', sourceAlbums: { review: 'Source album' } }).use(createAppI18n('en'))
  app.mount(host)
  const button = (label: string) => [...host.querySelectorAll('button')].find(item => item.textContent?.trim() === label)
  try {
    button('Start matching job')!.click()
    await vi.waitFor(() => {
      expect(host.textContent).toContain('Source album')
      expect(host.textContent).toContain('Album A')
      expect(host.textContent).toContain('Album B')
      expect(host.textContent).toContain('3:24')
      expect(host.textContent).toContain('3:26')
      expect(host.textContent).toContain('Downloaded on this device')
    })
    expect(host.querySelector('select')).toBeNull()
    expect(host.querySelector('input[type="checkbox"]')).toBeNull()
    const choice = [...host.querySelectorAll('button')].find(item => item.textContent?.includes('Album B'))!
    choice.click()
    await vi.waitFor(() => expect(host.textContent).toContain('Ready to import: 2 of 3'))
    await vi.waitFor(() => expect(button('Import playlist')?.disabled).toBe(false))
    button('Import playlist')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('import_confirm', {
      input: expect.objectContaining({ resolutions: [{ line_id: 'review', recording_id: 'two' }], also_like: false }),
    }))
    const call = vi.mocked(invoke).mock.calls.find(([command]) => command === 'import_confirm')
    expect(call?.[1]).not.toHaveProperty('input.create_missing')
  }
  finally {
    app.unmount()
    host.remove()
  }
})

it('leaves an unresolved JSON row for manual review without probing audio', async () => {
  const item = { line_id: 'missing', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 }
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return {
      preview: {
        id: 'preview', counts: { exact: 0, probable: 0, unmatched: 1, duplicate: 0, unavailable: 0 },
        items: [{ line_id: item.line_id, state: 'unmatched', payload: item, candidates: [] }],
      },
    }
    if (command === 'download_list') return []
    if (command === 'import_metadata_lookup') return args ? { tracks: [] } : { providers: ['monochrome'] }
    throw new Error(`Unexpected ${command}`)
  })
  const host = document.createElement('div')
  document.body.append(host)
  const app = createApp(ImportConfirmation, { source: 'json', items: [item], initialTitle: 'Playlist' }).use(createAppI18n('en'))
  app.mount(host)
  try {
    ;[...host.querySelectorAll('button')].find(item => item.textContent?.trim() === 'Start matching job')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('import_metadata_lookup',
      expect.objectContaining({ provider: 'monochrome', title: item.title })))
    expect(host.querySelector('[data-import-match]')).toBeNull()
    expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).not.toContain('search_music')
    expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).not.toContain('check_music_source')
  } finally {
    app.unmount()
    host.remove()
  }
})

it('lets the user review local and grouped external matches while another track is still searching', async () => {
  const items = [
    { line_id: 'local', title: 'Local song', artists: ['Artist'] },
    { line_id: 'first', title: 'more than words', artists: ['Hitsujibungaku'] },
    { line_id: 'slow', title: 'Slow song', artists: ['Artist'] },
  ]
  let finishSearch: (() => void) | undefined
  const waiting = new Promise<void>(resolve => { finishSearch = resolve })
  const localCandidate = {
    id: 'existing', title: 'Local song', artists: [{ id: 'artist', name: 'Artist' }],
    version_kind: 'original', duration_ms: 100000, metadata: { album_title: 'Local album', revision: 1, status: 'catalog' },
  }
  const artist = { id: 'artist', name: 'Hitsujibungaku', artwork: null }
  const track = { title: 'more than words', artist, duration_ms: 289000, explicit: false }
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return {
      preview: {
        id: 'preview', counts: { exact: 0, probable: 1, unmatched: 2, duplicate: 0, unavailable: 0 },
        items: items.map(item => ({
          line_id: item.line_id, payload: item, state: item.line_id === 'local' ? 'probable' : 'unmatched',
          candidates: item.line_id === 'local' ? [localCandidate] : [],
        })),
      },
    }
    if (command === 'download_list') return []
    if (command === 'import_metadata_lookup') {
      if (!args) return { providers: ['deezer'] }
      const query = String('title' in args ? args.title : '')
      if (query.includes('Slow song')) {
        await waiting
        return { tracks: [], partial: false }
      }
      return { tracks: [
        { ...track, id: '101', album: { id: '11', title: 'more than words' } },
        { ...track, id: '102', album: { id: '12', title: 'more than words' } },
        { ...track, id: '103', album: { id: '13', title: '12 hugs (like butterflies)' } },
      ], partial: false }
    }
    if (command === 'search_music') return []
    if (command === 'discovery_import_recording') return { id: 'new-recording' }
    return null
  })
  const host = document.createElement('div')
  document.body.append(host)
  const app = createApp(ImportConfirmation, {
    source: 'json', items, initialTitle: 'Playlist', sourceAlbums: { first: 'Different edition' },
  }).use(createAppI18n('en'))
  app.mount(host)
  const buttons = () => [...host.querySelectorAll('button')]
  const matches = () => [...host.querySelectorAll<HTMLButtonElement>('[data-import-line="first"] [data-import-match]')]
  try {
    buttons().find(item => item.textContent?.trim() === 'Start matching job')!.click()
    await vi.waitFor(() => {
      expect(host.textContent).toContain('Now: Slow song')
      expect(matches()).toHaveLength(2)
      expect(host.querySelectorAll('[data-import-match]')).toHaveLength(3)
      expect(host.textContent).toContain('Needs choice (2)')
      expect(host.querySelectorAll('section[aria-labelledby="import-review-heading"]')).toHaveLength(1)
      expect(host.textContent).not.toContain('External lookup')
      expect(matches().every(button => !button.disabled)).toBe(true)
      expect(host.textContent).toContain('Choose a match')
    })
    const local = buttons().find(item => item.textContent?.includes('Local album'))!
    expect(local.disabled).toBe(false)
    local.click()
    const skip = () => buttons().find(item => item.closest('[data-import-line="first"]') && item.textContent?.trim() === 'Skip')
    skip()!.click()
    await vi.waitFor(() => expect(host.textContent).toContain('Skipped (1)'))
    buttons().find(item => item.textContent?.trim() === 'Skipped (1)')!.click()
    await vi.waitFor(() => expect(matches()).toHaveLength(2))
    matches()[0]!.click()
    buttons().find(item => item.textContent?.trim() === 'All')!.click()
    await vi.waitFor(() => {
      expect(host.textContent).toContain('Match accepted, awaiting processing')
      expect(host.textContent).toContain('Ready to import: 1 of 3')
      expect(host.querySelector('[data-import-line="local"] [aria-pressed="true"]')).not.toBeNull()
      expect(host.textContent).toContain('Ready (1)')
    })
    expect(invoke).not.toHaveBeenCalledWith('discovery_import_recording', expect.anything())
    finishSearch?.()
    await vi.waitFor(() => expect(host.textContent).toContain('Ready to import: 2 of 3'))
    expect(invoke).toHaveBeenCalledWith('discovery_import_recording', { providerId: '101', collectionImport: true })
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'import_preview')).toHaveLength(1)
  }
  finally {
    finishSearch?.()
    app.unmount()
    host.remove()
  }
})
