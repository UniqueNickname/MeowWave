import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'

const artwork: Record<string,string> = process.env.MEOWWAVE_MOBILE_REFERENCE_ARTWORK ? JSON.parse(readFileSync(process.env.MEOWWAVE_MOBILE_REFERENCE_ARTWORK,'utf8')) : {}

for (const fixture of [{ width: 390, height: 844, locale: 'ru', library: 'Медиатека', play: 'Слушать все', queue: 'Очередь', home: 'Главная', back: 'Назад', open: 'Открыть плеер' }, { width: 320, height: 640, locale: 'en', library: 'Library', play: 'Play all', queue: 'Queue', home: 'Home', back: 'Back', open: 'Open player' }]) {
  test(`Ambient Glass shell keeps one native queue across routes (${fixture.locale})`, async ({ page }, info) => {
    test.setTimeout(120000)
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale, artwork }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'ambientQueueCalls', [])
      const cover = document.createElement('canvas')
      cover.width = cover.height = 32
      const brush = cover.getContext('2d')!
      brush.fillStyle = '#cc628c'
      brush.fillRect(0,0,32,32)
      brush.fillStyle = '#f9d590'
      brush.fillRect(6,6,20,20)
      artwork.release ??= cover.toDataURL('image/jpeg')
      const entry = { id: 'entry', recording_id: 'track', title: 'Go-Getters', artist: 'Mori Calliope', duration_ms: 196000 }
      const state = { loaded: true, queue_id: 'q', revision: 1, sequence: 1, size: 0, current: null as typeof entry | null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [] as typeof entry[], next_offset: null }
      const playlist = { id: 'playlist', title: 'Anime On Replay', revision: 1, item_count: 76, cover_recording_id: 'playlist-cover' }
      const playlistPages = { offsets: [] as number[], allowedOffset: 0 }
      Reflect.set(window, 'androidPlaylistPages', playlistPages)
      const artist = { id: 'artist', name: 'Mori Calliope' }
      const release = { id: 'release', group_id: 'group', title: 'PHANTOMIME', artists: [artist], type: 'album', release_date: '2024' }
      const track = { id: 'track', title: entry.title, artists: [artist], duration_ms: entry.duration_ms, metadata: { release_id: 'release', album_title: release.title } }
      Reflect.set(window, 'ambientCommands', [])
      Reflect.set(window, 'ambientBackground', null)
      let lyricsOffset = 0
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
          if (name === 'android_sync_status' || name === 'android_sync_wake') return { state: 'ready', recordings: 100, playlists: 1, likes: 1, pending: 0, conflicts: 0, staged: 0 }
          Reflect.get(window, 'ambientCommands').push({ name, args })
          if (name === 'android_personal') {
            const request = args.request as { action: string, kind?: string, cache_only?: boolean, cursor?: string }
            const collection = { id:'daily',kind:'daily_mix',state:'ready',slot:'2026-12-23',published_at:'2026-12-23T00:00:00Z' }
            const items=[{ position:0,recording_id:'track',recording:track },{ position:1,recording_id:'second',recording:{...track,id:'second',title:'Second track'} }]
            if(request.action==='collections')return {items:request.kind==='daily_mix'?[collection]:[],has_more:false}
            if(request.action==='stations')return request.cursor === 'radio-next' ? {items:[{id:'station2',seed_kind:'artist',seed_id:'artist',title:'Second station'}],has_more:false} : {items:[{id:'station',seed_kind:'recording',seed_id:'track',title:'Spiral'}],has_more:true,next_cursor:'radio-next'}
            if(request.action==='radio')return {items,station_id:'station',snapshot_revision:1,cached:request.cache_only}
            if(request.action==='items')return {items,collection,has_more:false,cached:request.cache_only}
            if(request.action==='save_radio')return playlist
            if(request.action==='history')return {items:[
              {id:'attempt',recording_id:'track',started_at:'2026-12-23T00:00:00Z',listened_ms:120000,context:{kind:'playlist',id:'playlist'}},
              {id:'attempt2',recording_id:'second',started_at:'2026-12-22T00:00:00Z',listened_ms:60000,context:{kind:'artist',id:'artist'}},
              {id:'attempt3',recording_id:'track',started_at:'2026-12-21T00:00:00Z',listened_ms:30000,context:{kind:'album',id:'release'}},
            ],has_more:false}
            if(request.action==='stats')return {items:[{key:'track',dimension:'recording',listened_ms:120000,qualified:1}],has_more:false}
          }
          if(name === 'android_background_read')return {result:Reflect.get(window,'ambientBackground')}
          if(name === 'android_lyrics_control') {
            const command=args.command as {action:string,offset_ms?:number}
            if(command.action==='offset'){lyricsOffset=command.offset_ms ?? 0;return {result:{offset_ms:lyricsOffset}}}
            return {result:{format:'lrc',text:'[00:00.00]First fixture line\n[00:40.00]Second fixture line',offset_ms:lyricsOffset,cached:true}}
          }
          if (name === 'android_browse') {
            const query = args.browse as { action: string, id?: string }
            // The download snapshot can acquire a thumbnail after a previous miss.
            if (query.action === 'album_artwork' && query.id === '12') {
              if (Reflect.get(window, 'artworkThrottled')) return { artwork: artwork.release }
              Reflect.set(window, 'artworkThrottled', true)
              return { artwork: null, retry_after: 1 }
            }
            if (query.action === 'artwork' && locale === 'ru' && query.id === 'release') return { artwork: null }
            if (query.action === 'artwork') return { artwork: artwork[query.id === 'playlist-cover' ? 'playlist' : query.id ?? ''] ?? null }
            if (query.action === 'search') return { items: [{kind:'artist',artist},{kind:'release',release},{kind:'recording',recording:track}], has_more:false, next_cursor:null }
            if (query.action === 'artist') return artist
            if (query.action === 'release') return locale === 'ru' ? { ...release, discovery_id: '12' } : release
            if (query.action === 'album_page' && query.id === '12') return {
              tracks: Array.from({ length: 15 }, (_,i) => ({ id:String(42+i), title:i ? `Song ${i}` : track.title, artist, duration_ms:track.duration_ms })), next_offset:null,
            }
            if (query.action === 'import_album_recordings' && query.id === '12') {
              if (Reflect.get(window, 'importedAlbum')) throw new Error('Second album import')
              Reflect.set(window,'importedAlbum',true)
              return Array.from({ length: 15 }, (_,i) => ({ ...track, id:i ? `track-${i}` : track.id }))
            }
            if (query.action === 'import_track' && query.id === '42') return track
            if (query.action === 'release_tracks' && locale === 'ru') return { items: [], has_more:false, next_cursor:null }
            if (query.action === 'discography') {
              if (locale === 'en') throw new Error('offline')
              return { release_card_aliases: { 14: '13' }, albums: [{ id: '12', title: 'Remote album', artist, release_type: 'album' }, { id: '13', title: release.title }] }
            }
            if (query.action === 'import_album' && query.id === '12') return release
            if (query.action === 'artist_releases') return {items:[{...release,discovery_id:'14'}],has_more:false,next_cursor:null}
            if (query.action === 'release_tracks' || query.action === 'artist_tracks') return {items:[track],has_more:false,next_cursor:null}
          }
          if (name === 'android_sync_collection_page') return { items: args.kind === 'save_album' ? [{entity_id:'group',metadata:release}] : args.kind === 'follow_artist' ? [{entity_id:'artist',metadata:artist}] : [{entity_id:'track',metadata:track}],next_offset:null }
          if (name === 'android_sync_collection_state' || name === 'android_sync_set_collection') return {active:true,version:1,pending:false,conflict:false}
          if (name === 'android_sync_catalog_page') return {items:[track],next_key:null}
          if (name === 'android_sync_playlist_list') return { items: [playlist], next_offset: null }
          if (name === 'android_sync_playlist_read') {
            const offset = Number(args.offset ?? 0)
            const limit = Number(args.limit ?? 20)
            if (limit === 20) {
              playlistPages.offsets.push(offset)
              while (offset > playlistPages.allowedOffset) await new Promise(resolve => setTimeout(resolve, 10))
            }
            const count = Math.min(limit, playlist.item_count - offset)
            const rows = Array.from({ length: count }, (_, index) => {
              const number = offset + index + 1
              return number === 1 ? { id: 'item', recording_id: 'track', metadata: track } : {
                id: `item-${number}`, recording_id: `fixture-${number}`, metadata: { ...track, id: `fixture-${number}`, title: `Synthetic playlist ${number}` },
              }
            })
            return { playlist_id: playlist.id, playlist, items: rows, next_offset: offset + count < playlist.item_count ? offset + count : null, pending: false, conflict: false }
          }
          if (name === 'android_sync_recording') return { requested_id: 'track', canonical_id: 'track', recording: { id: 'track', title: entry.title, artists: [{ name: entry.artist }] } }
          if (name === 'android_sync_like_state') return { active: true, version: 1, pending: false, conflict: false }
          if (name === 'android_download_control' && (args.command as {action:string}).action === 'enqueue_release') Reflect.set(window, 'ambientAlbumDownload', args.command)
          if (name === 'android_download_control') {
            const saved = locale === 'ru' ? [{
              recording_id: 'fixture-2', release_id: 'other', title: 'Cached', artist: artist.name,
              state: 'ready', size: 12, bytes: 12, mime: 'audio/flac', cover: artwork.release, error: null,
            }] : []
            if (Reflect.get(window,'ambientAlbumDownload') && locale === 'ru') {
              saved.push({ ...saved[0]!, recording_id: track.id, release_id: release.id })
            }
            return { items: saved, settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: saved.length, saved_bytes: saved.length * 12, total: saved.length, next_offset: null }
          }
          if (name === 'android_playback_queue') {
            Reflect.get(window, 'ambientQueueCalls').push(args)
            Object.assign(state, { size: 76, current: entry, duration_ms: 196000, position_ms: 42100, playing: true, play_when_ready: true, items: [entry] })
          }
          if (name.startsWith('android_playback_')) return { ...state, sequence: ++state.sequence }
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, { ...fixture, artwork })
    await page.goto('/')
    await expect(page.getByRole('heading', { name: fixture.home, exact: true })).toBeVisible()
    await expect(page.getByText('Anime On Replay', { exact: true }).first()).toBeVisible()
    if (artwork.playlist) {
      const playlistCard = page.getByRole('button', { name: /Anime On Replay/ }).first()
      await playlistCard.scrollIntoViewIfNeeded()
      await expect(playlistCard.locator('img')).toBeVisible()
    }
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-home.png') })
    await page.getByRole('button', { name: /Anime On Replay/ }).first().click()
    await expect(page.getByText('Go-Getters', { exact: true })).toBeVisible()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'androidPlaylistPages').offsets)).toEqual([0, 20])
    await expect(page.getByText('Synthetic playlist 20', { exact: true })).toHaveCount(1)
    await expect(page.getByText('Synthetic playlist 2', { exact:true }).locator('xpath=ancestor::button').locator('img')).toBeVisible()
    await expect(page.getByText('Synthetic playlist 21', { exact: true })).toHaveCount(0)
    await page.evaluate(() => { Reflect.get(window, 'androidPlaylistPages').allowedOffset = Infinity })
    await expect(page.getByText('Synthetic playlist 76', { exact: true })).toHaveCount(1)
    expect(await page.evaluate(() => Reflect.get(window, 'androidPlaylistPages').offsets)).toEqual([0, 20, 40, 60])
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-playlist.png') })
    await page.getByRole('button', { name: fixture.play, exact: true }).click()
    await page.getByRole('button', { name: fixture.open, exact: true }).click()
    await expect(page.getByRole('slider')).toBeVisible()
    if (artwork.track) await expect(page.locator('section[aria-label]').locator('img')).toBeVisible()
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-full-player.png') })
    await page.getByRole('button', { name: fixture.queue, exact: true }).click()
    await expect(page.getByRole('heading', { name: fixture.queue, exact: true })).toBeVisible()
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-queue.png') })
    await page.getByRole('button', { name: fixture.back, exact: true }).click()
    await expect(page.getByRole('slider')).toBeVisible()
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Закрыть плеер' : 'Close player' }).click()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Поиск' : 'Search', exact: true }).click()
    await page.locator('#android-mobile-search').fill('Mori Calliope')
    await page.getByRole('button', { name: /^Mori Calliope/ }).click()
    await expect(page.getByRole('heading', { name: 'Mori Calliope', exact: true }).last()).toBeVisible()
    await expect(page.getByText('PHANTOMIME', { exact: true })).toHaveCount(1)
    await expect(page.getByText('PHANTOMIME', { exact: true })).toBeVisible()
    if (fixture.locale === 'ru') {
      await expect(page.getByText('Remote album')).toBeVisible()
      await expect(page.getByRole('button',{name:/Remote album/}).locator('img')).toBeVisible()
    }
    else await expect(page.getByText('Remote album')).toHaveCount(0)
    if (artwork.artist) await expect(page.locator('section img').first()).toBeVisible()
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-artist.png') })
    await page.getByRole('button', { name: fixture.locale === 'ru' ? /Remote album/ : /PHANTOMIME/ }).click()
    await expect(page.getByText('Go-Getters', { exact: true }).first()).toBeVisible()
    const button = page.getByRole('button', { name: fixture.locale === 'ru' ? 'Скачать альбом' : 'Download album', exact:true })
    await expect(button).toBeEnabled()
    await expect(page.getByRole('button', {name:fixture.locale==='ru'?'Убрать альбом из медиатеки':'Remove album from library',exact:true}).locator('svg[fill="currentColor"]')).toBeVisible()
    if (fixture.locale === 'ru') {
      await expect(page.locator('section h2').filter({ hasText: 'PHANTOMIME' })).toBeVisible()
      await expect(page.locator('article button img')).toHaveCount(0)
    }
    await button.click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window,'ambientAlbumDownload'))).toEqual({
      action:'enqueue_release', release_id:'release', allow_metered:false,
      ...(fixture.locale === 'ru' ? {recording_ids: Array.from({ length:15 }, (_,i) => i ? `track-${i}` : 'track')} : {}),
    })
    const albumHeader = page.locator('section > div').filter({ has: page.getByRole('heading', { name: 'PHANTOMIME', exact:true }) })
    await expect(albumHeader.locator(':scope > div:first-child img')).toBeVisible()
    await expect(page.locator('article button img').first()).toBeVisible()
    await expect(page.locator('article button img')).toHaveCount(fixture.locale === 'ru' ? 15 : 1)
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-album.png') })
    if (fixture.locale === 'ru') await page.getByRole('button', { name: /^Song 11/ }).click()
    else await page.getByRole('button', { name: fixture.play, exact: true }).click()
    const trackMenu = page.getByRole('article').filter({ hasText: 'Go-Getters' }).getByRole('button', { name: fixture.locale === 'ru' ? 'Ещё действия' : 'More actions', exact: true })
    await trackMenu.click()
    await expect(page.getByRole('dialog')).toBeVisible()
    await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-track-sheet.png') })
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Играть следующим' : 'Play next', exact: true }).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await trackMenu.click()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Добавить в очередь' : 'Add to queue', exact: true }).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await trackMenu.click()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Слушать трек' : 'Play track', exact: true }).click()
    expect(await page.evaluate(() => Reflect.get(window, 'ambientQueueCalls'))).toEqual([
      { source: { source: 'playlist', playlist_id: 'playlist' }, shuffle: false, startRecordingId: null },
      { source: fixture.locale === 'ru'
        ? { source: 'release', release_id: 'release', recording_ids: Array.from({ length:15 }, (_,i) => i ? `track-${i}` : 'track') }
        : { source: 'release', release_id: 'release' }, shuffle: false, startRecordingId: fixture.locale === 'ru' ? 'track-11' : null },
      { source: { source: 'single', recording_id: 'track' }, shuffle: false, startRecordingId: null },
    ])
    const commands = await page.evaluate(() => Reflect.get(window, 'ambientCommands') as Array<{name:string,args:unknown}>)
    expect(commands.filter(row => row.name === 'android_playback_control').map(row => row.args)).toEqual([
      {control:{action:'play_next',recording_id:'track'}},
      {control:{action:'append',recording_id:'track'}},
    ])
    expect(commands.filter(row => row.name === 'android_browse').some(row => JSON.stringify(row.args).includes('"action":"search"'))).toBe(true)
    expect(commands.every(row => /^(?:native_runtime|android_)/.test(row.name))).toBe(true)
    expect(JSON.stringify(commands)).not.toContain('storage_audio')
    await page.getByRole('button',{name:fixture.locale==='ru'?'Радио':'Radio',exact:true}).click()
    await expect(page.getByRole('button',{name:/Spiral/}).first()).toBeVisible()
    await expect(page.getByRole('button',{name:/Second station/})).toBeVisible()
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-radio-stations.png') })
    await page.getByRole('button',{name:/Spiral/}).first().click()
    await expect(page.getByText('Second track',{exact:true})).toBeVisible()
    await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'ambientQueueCalls').length)).toBe(3)
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-radio.png') })
    await page.getByRole('button',{name:fixture.locale==='ru'?'Слушать':'Play',exact:true}).click()
    await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'ambientQueueCalls').at(-1))).toEqual({source:{source:'personal',recording_ids:['track','second'],collection_id:'station',context_kind:'radio'},shuffle:false,startRecordingId:null})
    await page.getByRole('button',{name:fixture.locale==='ru'?'В плейлист':'To playlist',exact:true}).click()
    await expect(page.getByRole('dialog')).toBeVisible()
    await page.getByRole('dialog').getByRole('button',{name:fixture.locale==='ru'?'Сохранить':'Save',exact:true}).click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'ambientCommands').some((row:{name:string,args:{request?:{action:string}}})=>row.name==='android_personal'&&row.args.request?.action==='save_radio'))).toBe(true)
    // The original tiny cover is never stretched into the ambient background.
    const backgroundImage=page.locator('[data-ambient-background] img').last()
    await expect.poll(async()=>await backgroundImage.getAttribute('src')).not.toMatch(/^data:image\//)
    await page.evaluate(()=>{Reflect.set(window,'ambientBackground',{artwork:'data:image/jpeg;base64,invalid'})})
    // Open a page with its own artwork source, exercising the read-only request.
    await page.getByRole('button',{name:fixture.library,exact:true}).click()
    if (fixture.locale === 'ru') {
      await page.getByRole('button',{name:/Скачанные треки/}).click()
      await expect(page.getByRole('heading',{name:'Скачанные треки',level:2})).toBeVisible()
      await expect(page.getByRole('button',{name:/Cached/}).first()).toBeVisible()
      await expect(page.getByText('FLAC',{exact:true}).first()).toBeVisible()
      await expect(page.getByText(/Проверить качество|GiB/)).toHaveCount(0)
      await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-saved.png') })
      await page.getByRole('button',{name:fixture.back,exact:true}).click()
    }
    await page.getByRole('button',{name:/Anime On Replay/}).click()
    await expect.poll(async()=>await backgroundImage.getAttribute('src')).not.toMatch(/^data:image\//)
    await page.evaluate(()=>{
      const canvas=document.createElement('canvas');canvas.width=1024;canvas.height=1024
      const ctx=canvas.getContext('2d');if(!ctx)throw new Error('canvas unavailable');ctx.fillStyle='#263e5a';ctx.fillRect(0,0,1024,1024)
      Reflect.set(window,'ambientBackground',{artwork:canvas.toDataURL('image/webp')})
    })
    await page.getByRole('button',{name:fixture.home,exact:true}).click()
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-home-playing.png') })
    await expect.poll(async()=>await backgroundImage.getAttribute('src')).toMatch(/^data:image\/webp;base64,/)
    await page.getByRole('button',{name:fixture.open,exact:true}).click()
    await page.getByRole('button',{name:fixture.locale==='ru'?'Текст':'Lyrics',exact:true}).click()
    await expect(page.getByRole('button',{name:'Second fixture line',exact:true})).toHaveAttribute('aria-current','true')
    await page.getByRole('button',{name:fixture.locale==='ru'?'На 100 мс раньше':'100 ms earlier',exact:true}).click()
    await expect(page.getByRole('button',{name:'-100 ms',exact:true})).toBeVisible()
    await page.getByRole('button',{name:'Second fixture line',exact:true}).click()
    await expect.poll(()=>page.evaluate(()=>Reflect.get(window,'ambientCommands').some((row:{name:string,args:{control?:{action:string,position_ms?:number}}})=>row.name==='android_playback_control'&&row.args.control?.action==='seek'&&row.args.control.position_ms===39900))).toBe(true)
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-lyrics.png') })
    await expect(page.getByRole('button',{name:fixture.home,exact:true})).toHaveCount(0)
    await page.getByRole('button',{name:fixture.back,exact:true}).click()
    await page.getByRole('button',{name:fixture.locale==='ru'?'Закрыть плеер':'Close player',exact:true}).click()
    await page.getByRole('button',{name:fixture.home,exact:true}).click()
    await page.getByRole('button',{name:fixture.locale==='ru'?'Настройки':'Settings',exact:true}).click()
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-settings.png') })
    await page.getByRole('button',{name:fixture.locale==='ru'?/Общие настройки/:/General settings/}).click()
    await page.locator('#mobile-track-backdrop').click()
    await expect(page.locator('#mobile-track-backdrop')).toHaveAttribute('aria-checked','false')
    await page.locator('#mobile-collection-backdrop').click()
    await expect(page.locator('#mobile-collection-backdrop')).toHaveAttribute('aria-checked','false')
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-general-settings.png') })
    await page.getByRole('button',{name:fixture.back,exact:true}).click()
    await expect.poll(async()=>await backgroundImage.getAttribute('src')).not.toMatch(/^data:image\//)
    const backgroundRequests = await page.evaluate(()=>Reflect.get(window,'ambientCommands').filter((row:{name:string})=>row.name==='android_background_read').length)
    await page.getByRole('button',{name:fixture.locale==='ru'?'История прослушиваний':'Listening history',exact:true}).click()
    await expect(page.getByText('Go-Getters',{exact:true}).first()).toBeVisible()
    await expect(page.getByText(fixture.locale==='ru'?'2 мин':'2 min',{exact:true})).toBeVisible()
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-history.png') })
    await page.getByRole('button',{name:fixture.back,exact:true}).click()
    await page.getByRole('button',{name:fixture.locale==='ru'?'Статистика':'Statistics',exact:true}).click()
    await expect(page.getByText(fixture.locale==='ru'?'2 мин':'2 min',{exact:true})).toBeVisible()
    await page.screenshot({ animations:'disabled',path:info.outputPath('mobile-statistics.png') })
    await page.getByRole('button',{name:fixture.locale==='ru'?'Поиск':'Search',exact:true}).click()
    await page.locator('#android-mobile-search').fill('Mori Calliope')
    await page.getByRole('button',{name:/^Mori Calliope/}).click()
    await page.getByRole('button',{name:fixture.locale==='ru'?'Открыть радио':'Open radio',exact:true}).click()
    await expect(page.getByText('Second track',{exact:true})).toBeVisible()
    const finalCalls = await page.evaluate(()=>Reflect.get(window,'ambientCommands') as Array<{name:string,args:{request?:{action:string,seed_kind?:string}}}>)
    expect(finalCalls.filter(row=>row.name==='android_background_read')).toHaveLength(backgroundRequests)
    expect(finalCalls.some(row=>row.name==='android_personal'&&row.args.request?.action==='radio'&&row.args.request.seed_kind==='artist')).toBe(true)
    expect(JSON.stringify(finalCalls)).not.toContain('storage_audio')


  })
}
