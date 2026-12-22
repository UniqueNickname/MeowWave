import { expect, test } from '@playwright/test'

for (const scenario of [{ locale: 'en', theme: 'dark', width: 1360 }, { locale: 'ru', theme: 'light', width: 480 }]) {
  test(`Yandex import creates and fills a playlist while analysis continues (${scenario.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 900 })
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      const calls: string[] = []
      let imported: {line_id:string; recording_id:string}[] = []
      let created = false
      let releaseArtist!: () => void
      const artistGate = new Promise<void>(resolve => { releaseArtist = resolve })
      Reflect.set(window, 'releaseYandexArtist', releaseArtist)
      const playlist = () => ({id:'playlist',title:'Fixture playlist',description:null,revision:imported.length+1,item_count:imported.length})

      const tracks = [
        { provider_ref:'yandex:1', title:'First song',artists:['Artist A'],duration_ms:123000,available:true },
        { provider_ref:'yandex:2', title:'Second song',artists:['Artist A'],duration_ms:124000,available:true },
        { provider_ref:'yandex:3', title:'Third song',artists:['Artist B'],duration_ms:125000,available:true },
      ]
      Reflect.set(window, 'yandexCalls', calls)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform:'windows',version:'0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status:'active',username:'Listener',id:'demo',role:'user',version:1 }
          if (name === 'import_jobs') return { scope:'fixture',jobs:[] }
          if (name === 'download_inventory_snapshot') return { revision:'first',items:[] }
          if (name === 'yandex_music') {
            const action = args?.action as { kind: string }
            if (action.kind === 'status') return {login:'Listener',device_login:true,remember_supported:true,open_browser_supported:true}
            if (action.kind === 'collections') return {collections:[{id:'123',title:'Fixture playlist',count:3}]}
            if (action.kind === 'tracks') return {title:'Fixture playlist',tracks,omitted:0}
          }
          if (name === 'import_preview') {
            const input = args?.input as { items: {line_id:string;title:string;artists:string[];duration_ms:number}[] }
            return {preview:{id:'preview',items:input.items.map((item, i) => ({
              line_id:item.line_id,state:'exact',payload:item,
              recording:{id:`recording-${i}`,title:item.title,artists:item.artists.map(name => ({id:name,name})),duration_ms:item.duration_ms,version_kind:'original'},
            }))}}
          }
          if (name === 'import_yandex_analyze') {
            const input = args?.input as { artist:string; track?:{title:string} }
            calls.push(input.track?.title ?? input.artist)
            if (!input.track && input.artist === 'Artist B') await artistGate
            await new Promise(resolve => setTimeout(resolve, input.track ? 160 : 800))
            return input.track ? {choice:null} : {done:true}
          }
          if (name === 'import_confirm') {
            const input = args?.input as {retry_yandex?:boolean;resolutions:typeof imported}
            if (input.retry_yandex) {
              calls.push('append')
              imported = [...imported, ...input.resolutions]
            } else {
              calls.push('create')
              created = true
            }
            return {preview_id:'preview',playlist:playlist(),imported:[...imported],skipped:[],unresolved:[]}
          }
          if (name === 'playlist_page') return {items:created?[playlist()]:[],next_cursor:null,cached:false}
          if (name === 'playlist_items') return {
            playlist:playlist(),next_cursor:null,cached:args?.localOnly===true,
            items:imported.map((item, i) => {
              const track = tracks[Number(item.recording_id.split('-')[1])]!
              return {id:`item-${i}`,recording_id:item.recording_id,order_key:i+1,recording:{
                id:item.recording_id,title:track.title,artists:track.artists.map(name=>({id:name,name})),
                duration_ms:track.duration_ms,version_kind:'original',metadata:{},like:{active:false,version:0},
              }}
            }),
          }
          if (name === 'catalog_page' || name === 'recommendations') return {items:[],next_cursor:null}
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums' || name === 'download_list') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    const ru = scenario.locale === 'ru'
    await page.goto('/#/settings/transfer')
    await page.getByRole('button',{name:ru?'Яндекс Музыка':'Yandex Music',exact:true}).click()
    await page.locator('article').filter({ hasText: 'Fixture playlist' }).getByRole('button',{name:ru?'Просмотреть коллекцию':'Preview collection'}).click()
    const start = page.getByRole('button',{name:ru?'Импортировать плейлист':'Import playlist',exact:true})
    await start.click()
    await expect(page.getByText(ru?'Анализирую исполнителя и альбомы: Artist A':'Analyzing artist and albums: Artist A',{exact:true})).toBeVisible()
    await expect(page.getByRole('button',{name:ru?'Импортировать плейлист':'Import playlist',exact:true})).toHaveCount(0)
    await expect(page.getByRole('button',{name:ru?'Открыть плейлист':'Open playlist'})).toBeVisible()
    await expect(page.getByText(ru?'Добавлено в плейлист: 2 из 3':'Added to playlist: 2 of 3',{exact:true})).toBeVisible()
    await expect(page.getByText(ru?'Примерно осталось: 1 мин.':'About 1 min remaining',{exact:true})).toBeVisible()
    await page.screenshot({path:info.outputPath('yandex-progress.png')})
    await page.getByRole('button',{name:ru?'Открыть плейлист':'Open playlist'}).click()
    await expect(page.getByText('First song',{exact:true})).toBeVisible()
    await expect(page.getByText('Second song',{exact:true})).toBeVisible()
    await expect(page.getByText('Third song',{exact:true})).toHaveCount(0)
    await page.screenshot({path:info.outputPath('yandex-partial-playlist.png')})
    await page.evaluate(() => Reflect.get(window,'releaseYandexArtist')())
    await expect(page.getByText('Third song',{exact:true})).toBeVisible()
    await page.goBack()
    await expect(page.getByText(ru?'Импортировано: 3. Не найдено: 0. Недоступно: 0.':'Imported: 3. Not found: 0. Unavailable: 0.',{exact:true})).toBeVisible()
    await expect(page.getByRole('button',{name:ru?'Открыть плейлист':'Open playlist'})).toBeVisible()
    const calls = await page.evaluate(() => Reflect.get(window,'yandexCalls'))
    expect(calls).toEqual(['create','Artist A','First song','append','Second song','append','Artist B','Third song','append'])
    await page.screenshot({path:info.outputPath('yandex-completed.png')})
  })
}
