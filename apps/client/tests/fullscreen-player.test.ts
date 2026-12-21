import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { createApp, h, ref } from 'vue'
import { useLyricsWorkspace } from '../src/features/lyrics'
import { createAppI18n } from '../src/shared/i18n'
import PlayerPresentation from '../src/widgets/local-player/ui/PlayerPresentation.vue'
import { mount, openCatalogLibrary, openQueueAction, openTrackMenu, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('fullscreen player', () => {
  it('centers the player without lyrics and shows a spinner only while loading', async () => {
    const host = document.createElement('div')
    document.body.append(host)
    const query = ref<{ title: string; artist: string }>()
    const workspace = useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 }))
    const previousInvoke = vi.mocked(invoke).getMockImplementation()!
    const app = createApp({
      render: () => h(PlayerPresentation, {
        title: 'Fixture track',
        artwork: null,
        expanded: true,
        showLyrics: true,
        lyricsWorkspace: workspace,
      }),
    }).use(createAppI18n('en'))
    app.mount(host)
    try {
      await vi.waitFor(() => expect(host.querySelector('#fullscreen-player[open]')).not.toBeNull())
      const stage = host.querySelector('#fullscreen-player')!.firstElementChild!
      const centeredClass = stage.className
      expect(host.querySelector('#lyrics-panel')).toBeNull()

      workspace.loading.value = true
      await vi.waitFor(() => expect(host.querySelector('#lyrics-panel [role="status"] svg')).not.toBeNull())
      expect(host.querySelector('#lyrics-panel [role="status"]')?.textContent?.trim()).toBe('')
      expect(host.querySelector('#lyrics-panel [role="status"]')?.getAttribute('aria-label')).toBeTruthy()
      expect(stage.className).not.toBe(centeredClass)

      vi.mocked(invoke).mockResolvedValue({ text: { format: 'plain', offset_ms: 0, lines: [{ text: 'Fixture verse' }] }, error: null, cached: false })
      query.value = { title: 'Fixture track', artist: 'Artist' }
      await vi.waitFor(() => expect(host.querySelector('#lyrics-panel')?.textContent).toContain('Fixture verse'))
      expect(host.querySelector('#lyrics-panel [role="status"]')).toBeNull()

      query.value = undefined
      await vi.waitFor(() => expect(host.querySelector('#lyrics-panel')).toBeNull())
      expect(stage.className).toBe(centeredClass)

      workspace.loading.value = true
      await vi.waitFor(() => expect(host.querySelector('#lyrics-panel [role="status"] svg')).not.toBeNull())
      workspace.error.value = 'LYRICS_UNAVAILABLE'
      workspace.loading.value = false
      await vi.waitFor(() => expect(host.querySelector('#lyrics-panel')).toBeNull())
      expect(stage.className).toBe(centeredClass)
    } finally {
      vi.mocked(invoke).mockImplementation(previousInvoke)
      app.unmount()
      host.remove()
    }
  })

  it('shares playback and lyrics between the normal and expanded presentation', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    let position = 1000
    let nativeVolume = 0.6
    let releaseVolume: (() => void) | undefined
    const local = { title: 'Moonlit.wav', state: 'paused', duration_ms: 9000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      const likeableRecording = { ...recording.recording, like: { active: false, pending: false, conflict: false } }
      if (command === 'catalog_page') return { items: [{ ...recording, recording: likeableRecording }], next_cursor: null }
      if (command === 'player_recording') return likeableRecording
      if (command === 'audio_open') return { ...local, position_ms: position }
      if (command === 'audio_control') {
        const { action } = args as { action: { kind: string; position_ms?: number; value?: number } }
        if (action.kind === 'seek' && action.position_ms != null) position = action.position_ms
        if (action.kind === 'volume' && action.value !== undefined) {
          if (!releaseVolume) await new Promise<void>(resolve => { releaseVolume = resolve })
          nativeVolume = action.value
        }
        return { ...local, position_ms: position, volume: nativeVolume }
      }
      if (command === 'lyrics_resolve') {
        const text = { format: 'lrc', offset_ms: 0, lines: [
          { timestamp_ms: 0, text: 'Fixture verse' },
          { timestamp_ms: 4000, text: 'Fixture chorus' },
        ] }
        const automatic = `lrclib:${'a'.repeat(64)}`
        return { text, error: null, cached: true, automatic_id: automatic, variants: [
          { id: automatic, text, cached: true, source: 'lrclib', sync: 'line' },
          { id: `lrc_red:${'b'.repeat(64)}`, text: { format: 'plain', offset_ms: 0, lines: [{ text: 'Alternate fixture' }] }, cached: false, source: 'lrc_red', language: 'en', sync: 'plain' },
        ] }
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu('Moonlit Signal')
    const add = '[aria-label="Add Moonlit Signal to queue"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await openQueueAction('Moonlit Signal', 'Open local file for Moonlit Signal')
    await vi.waitFor(() => expect(mount.querySelector('#toggle-lyrics')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#toggle-lyrics')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel [aria-current="true"]')?.textContent).toContain('Fixture verse'))
    await vi.waitFor(() => expect(mount.querySelector('#player-download')).not.toBeNull())
    const normalDownload = mount.querySelector('#player-download')!
    const normalVolume = mount.querySelector<HTMLInputElement>('#audio-volume')!
    expect(normalDownload.compareDocumentPosition(normalVolume) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    normalVolume.value = '34'
    normalVolume.dispatchEvent(new Event('input'))
    await vi.waitFor(() => expect(releaseVolume).toBeTypeOf('function'))
    expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'volume', value: 0.34 } })
    normalVolume.value = '0'
    normalVolume.dispatchEvent(new Event('input'))
    normalVolume.dispatchEvent(new Event('pointercancel'))
    await new Promise(resolve => setTimeout(resolve, 440))
    expect(normalVolume.value).toBe('0')
    expect(nativeVolume).toBe(0.6)
    releaseVolume!()
    await vi.waitFor(() => expect(nativeVolume).toBe(0))

    const artworkButton = mount.querySelector<HTMLButtonElement>('#player-artwork')!
    await vi.waitFor(() => expect(mount.querySelector('#player-like')).not.toBeNull())
    const normalLike = mount.querySelector('#player-like')!
    const normalMenu = artworkButton.parentElement!.querySelector('[aria-haspopup="dialog"]')!
    expect(normalLike.parentElement).toBe(artworkButton.parentElement)
    expect(normalMenu.parentElement).toBe(artworkButton.parentElement)
    expect(artworkButton.disabled).toBe(false)
    artworkButton.focus()
    artworkButton.click()
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player[open] #lyrics-panel')).not.toBeNull())
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player #player-like')).not.toBeNull())
    const fullLike = mount.querySelector('#fullscreen-player #player-like')!
    const shuffle = mount.querySelector('#fullscreen-player [aria-label="Shuffle"]')!
    const repeat = mount.querySelector('#fullscreen-player [aria-label^="Repeat "]')!
    const fullMenu = shuffle.parentElement!.querySelector('[aria-haspopup="dialog"]')!
    expect(fullLike.nextElementSibling).toBe(shuffle)
    expect(repeat.nextElementSibling).toBe(fullMenu)
    expect(mount.querySelectorAll('#player-like')).toHaveLength(1)
    const fullVolume = mount.querySelector<HTMLInputElement>('#fullscreen-player #audio-volume')!
    expect(fullVolume.value).toBe('0')
    const fullDownload = mount.querySelector('#fullscreen-player #player-download')!
    expect(fullVolume.compareDocumentPosition(fullDownload) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(mount.querySelectorAll('#player-download')).toHaveLength(1)
    expect(mount.querySelectorAll('#lyrics-panel')).toHaveLength(1)
    expect(mount.querySelectorAll('#audio-position')).toHaveLength(1)
    expect(mount.querySelector<HTMLInputElement>('#audio-position')?.value).toBe('1000')
    mount.querySelector<HTMLButtonElement>('#fullscreen-player #toggle-lyrics')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player #lyrics-panel')).toBeNull())
    mount.querySelector<HTMLButtonElement>('#fullscreen-player #toggle-lyrics')!.click()
    await vi.waitFor(() => expect(mount.querySelectorAll('#fullscreen-player #lyrics-panel li button')).toHaveLength(2))
    mount.querySelector<HTMLButtonElement>('#lyrics-timing-earlier')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-timing-reset')?.textContent).toContain('+100 ms'))
    expect(mount.querySelector<HTMLInputElement>('#audio-position')?.value).toBe('1000')
    expect(vi.mocked(invoke).mock.calls.some(([command, args]) => command === 'audio_control' && (args as { action?: { kind?: string } })?.action?.kind === 'seek')).toBe(false)
    const lines = mount.querySelectorAll<HTMLButtonElement>('#fullscreen-player #lyrics-panel li button')
    lines[1]!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel [aria-current="true"]')?.textContent).toContain('Fixture chorus'))
    expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'seek', position_ms: 3900 } })
    mount.querySelector<HTMLButtonElement>('#close-fullscreen-player')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player')).toBeNull())
    expect(mount.querySelector('#lyrics-panel [aria-current="true"]')?.textContent).toContain('Fixture chorus')
    expect(mount.querySelector<HTMLInputElement>('#audio-position')?.value).toBe('3900')
    expect(mount.querySelector('#lyrics-timing-reset')?.textContent).toContain('+100 ms')
    expect(document.activeElement?.id).toBe('player-artwork')
    expect(mount.querySelector('#player-like')?.parentElement).toBe(mount.querySelector('#player-artwork')?.parentElement)
    expect(invoke).not.toHaveBeenCalledWith('audio_control', { action: { kind: 'stop' } })
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'lyrics_resolve')).toHaveLength(1)
    mount.querySelector<HTMLButtonElement>('#lyrics-timing-later')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-timing-reset')?.textContent).toContain('0 ms'))
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel [aria-current="true"]')?.textContent).toContain('Fixture verse'))
    mount.querySelector<HTMLButtonElement>('#lyrics-timing-later')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-timing-reset')?.textContent).toContain('-100 ms'))
    mount.querySelector<HTMLButtonElement>('#lyrics-timing-reset')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-timing-reset')?.textContent).not.toContain('-100 ms'))
    const lyricsGear = '#lyrics-panel button[aria-label="Lyrics settings"]'
    const lyricsMenu = '#lyrics-panel [role="menu"][aria-label="Lyrics settings"]'
    await vi.waitFor(() => expect(mount.querySelector(lyricsGear)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(lyricsGear)!.click()
    await vi.waitFor(() => {
      expect(mount.querySelector(`${lyricsMenu} [role="menuitemradio"][aria-label="Automatic"]`)?.getAttribute('aria-checked')).toBe('true')
      expect(mount.querySelector(`${lyricsMenu} [role="menuitemradio"][aria-label^="lrc.red"]`)).not.toBeNull()
    })
    mount.querySelector<HTMLButtonElement>(`${lyricsMenu} [role="menuitemradio"][aria-label^="lrc.red"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(lyricsMenu)).toBeNull())
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel')?.textContent).toContain('Alternate fixture'))
    mount.querySelector<HTMLButtonElement>('#toggle-fullscreen-player')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player[open]')).not.toBeNull())
    expect(mount.querySelector(`#fullscreen-player ${lyricsGear}`)).toBeNull()
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player #lyrics-panel')?.textContent).toContain('Alternate fixture'))
    expect(mount.querySelector('#fullscreen-player #lyrics-panel a')?.textContent).toBe('lrc.red')
    mount.querySelector('#fullscreen-player')!.dispatchEvent(new Event('cancel', { cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('#fullscreen-player')).toBeNull())
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel')?.textContent).toContain('Alternate fixture'))
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'lyrics_resolve')).toHaveLength(1)
  })
})
