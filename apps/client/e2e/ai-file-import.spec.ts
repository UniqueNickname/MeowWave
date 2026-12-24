import { expect, test } from '@playwright/test'

const playlistFiles = [
  { source: 'csv', name: 'Nyan.csv', content: 'title,artists,release,duration_ms\nFirst,Artist A,Album,125000\nSecond,Artist A,Album,126000\nThird,Artist B,Other,127000' },
  { source: 'json', name: 'Nyan.json', content: JSON.stringify({ tracks: [
    { trackName: 'First', artistName: 'Artist A', albumName: 'Album', duration_ms: 125000 },
    { trackName: 'Second', artistName: 'Artist A', albumName: 'Album', duration_ms: 126000 },
    { trackName: 'Third', artistName: 'Artist B', albumName: 'Other', duration_ms: 127000 },
  ] }) },
  { source: 'm3u8', name: 'Nyan.m3u8', content: '#EXTM3U\n#EXTINF:125,Artist A - First\na.mp3\n#EXTINF:126,Artist A - Second\nb.mp3\n#EXTINF:127,Artist B - Third\nc.mp3' },
]

for (const fixture of playlistFiles) {
test(`${fixture.source} file starts an ordered progressive playlist with one artist analysis per artist`, async ({ page }, info) => {
  await page.setViewportSize({ width: 1360, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    localStorage.setItem('meowwave.theme', 'dark')
    Reflect.set(window, 'isTauri', true)
    const calls: string[] = []
    Reflect.set(window, 'csvCalls', calls)
    let release!: () => void
    const gate = new Promise<void>(resolve => { release = resolve })
    Reflect.set(window, 'releaseCsvArtist', release)
    const imported: {line_id: string; recording_id: string}[] = []
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'fixture', role: 'user', version: 1 }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'import_metadata_lookup') return { providers: ['monochrome'], ai_enabled: true }
        if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
        if (name === 'import_preview') {
          const input = args?.input as {source: string; items: {line_id: string;title: string;artists: string[];duration_ms: number}[]}
          calls.push(input.source)
          return { preview: { id: 'preview', items: input.items.map((item, i) => ({
            line_id: item.line_id, state: 'exact', payload: item, recording: { id: `recording-${i}`, title: item.title,
              artists: item.artists.map(name => ({id:name,name})), duration_ms: item.duration_ms, version_kind: 'original' },
          })) } }
        }
        if (name === 'import_confirm') {
          const input = args?.input as {retry_yandex?: boolean; resolutions: typeof imported}
          calls.push(input.retry_yandex ? 'append' : 'create')
          if (input.retry_yandex) imported.push(...input.resolutions)
          return { preview_id:'preview',playlist:{id:'playlist',title:'CSV',item_count:imported.length,revision:imported.length+1}, imported:[...imported],skipped:[],unresolved:[] }
        }
        if (name === 'import_yandex_analyze') {
          const input = args?.input as {artist:string;track?:{title:string}}
          calls.push(input.track?.title ?? input.artist)
          if (!input.track && input.artist === 'Artist B') await gate
          return input.track ? {choice:null} : {done:true}
        }
        if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations') return {items:[],next_cursor:null}
        if (name === 'download_list' || name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/#/settings/transfer')
  await page.getByRole('button',{name:'File or text',exact:true}).click()
  const transfer = await page.evaluateHandle(file => {
    const data = new DataTransfer()
    data.items.add(new File([file.content], file.name))
    return data
  }, fixture)
  await page.getByRole('button', { name: /choose.*file/i }).dispatchEvent('drop', { dataTransfer: transfer })
  await page.getByRole('button',{name:'Import playlist',exact:true}).click()
  await expect(page.getByText('Added to playlist: 2 of 3',{exact:true})).toBeVisible()
  await expect(page.getByText('Analyzing artist and albums: Artist B',{exact:true})).toBeVisible()
  await expect(page.getByText('Matching results', { exact: true })).toHaveCount(0)
  await page.screenshot({path:info.outputPath(`${fixture.source}-progress.png`)})
  await page.evaluate(() => Reflect.get(window,'releaseCsvArtist')())
  await expect(page.getByText('Imported: 3. Not found: 0. Unavailable: 0.',{exact:true})).toBeVisible()
  expect(await page.evaluate(() => Reflect.get(window,'csvCalls'))).toEqual([fixture.source,'create','Artist A','First','append','Second','append','Artist B','Third','append'])
})
}

for (const { automatic, width, theme } of [
  { automatic: false, width: 530, theme: 'light' },
  { automatic: true, width: 390, theme: 'light' },
  { automatic: true, width: 1360, theme: 'dark' },
]) {
test(automatic ? `folder AI import starts after one confirmation and reports partial completion (${theme}, ${width}px)` : 'folder matching preselects AI-resolved recordings but never copies without confirmation', async ({ page }, info) => {
  await page.setViewportSize({ width, height: 1000 })
  await page.addInitScript(({ automatic, theme, debug }) => {
    localStorage.setItem('meowwave.locale','ru')
    localStorage.setItem('meowwave.theme',theme)
    Reflect.set(window,'isTauri',true)
    const calls: {name:string; args?:Record<string,unknown>}[] = []
    Reflect.set(window,'fileCalls',calls)
    const ids = ['b8b1ec13-df83-4ed4-9aab-f5bcd323a187','b8b1ec13-df83-4ed4-9aab-f5bcd323a188']
    const row = (title: string) => ({ name:'private.flac',file:{bytes:25,sha256:'a'.repeat(64)},modified_ms:1,
      tags:{title,album:'Album',artists:['Artist'],album_artists:[],composers:[],disc:1,track:1,duration_ms:125000,mbid:null,isrc:null,cover:null},sidecars:[],issues:[] })
    const rows = [row('First'),row('Second')]
    if (automatic) rows.push({ ...row('Duplicate'), issues: ['duplicate'] as never[] })
    const flags = rows.map((_, i) => i === 2 ? 'duplicate' : 'ready')
    const draft = {revision:0,origin:null,confirmed:null as unknown[] | null,decisions:{} as Record<string,unknown>}
    let copyComplete = false
    Reflect.set(window,'finishFileCopy', () => { copyComplete = true })
    const jobKey = 'fixture-local-ai-job'
    const readJob = () => JSON.parse(sessionStorage.getItem(jobKey) ?? 'null')
    const review = () => ({kind:'review',draft,rows:flags})
    let finish!: () => void
    const gate = new Promise<void>(resolve=>{finish=resolve})
    Reflect.set(window,'finishFileAi',finish)
    Reflect.set(window,'__TAURI_INTERNALS__',{
      async invoke(name: string, args?: Record<string,unknown>) {
        calls.push({name,args})
        if(name==='native_runtime')return {platform:'windows',version:'0.1'}
        if(name==='auth_connect'||name==='auth_profile')return {status:'active',username:'Listener',id:'fixture',role:'user',version:1}
        if(name==='import_jobs')return {scope:'fixture',jobs:[]}
        if(name==='download_inventory_snapshot')return {revision:'first',items:[]}
        if(name==='local_audio_scan'){
          const input=args?.request as {operation:string;indices?:number[];rows?:unknown[];phase?:string;offer_to_storage?:boolean;edit?:{kind:string;choices:{index:number;choice:unknown}[]}}
          if(input.operation==='diagnostics')return {kind:'diagnostics',path:debug?'fixture-local-scan.json':null,failed:false}
          if(input.operation==='resume')return {kind:'cancelled'}
          if(input.operation==='pick')return {kind:'started',id:'scan'}
          if(input.operation==='page')return {kind:'page',items:rows,offset:0,total:rows.length,end:'completed'}
          if(input.operation==='evidence')return {kind:'evidence',items:[]}
          if(input.operation==='review')return review()
          if(input.operation==='review_rows')return {kind:'review_rows',items:input.indices!.map(i=>rows[i])}
          if(input.operation==='review_edit'&&input.edit?.kind==='accept'){
            for(const {index,choice} of input.edit.choices) draft.decisions[index]={choice,origin:{kind:'batch'},excluded:false}
            draft.revision++
            return review()
          }
          if(input.operation==='review_edit'&&input.edit?.kind==='confirm'){
            draft.confirmed=Object.entries(draft.decisions).map(([index,item])=>({index:Number(index),recording_id:(item as {choice:{recording_id:string}}).choice.recording_id,declared_origin:null}))
            draft.revision++
            return review()
          }
          if(input.operation==='start_import'){
            if(!draft.confirmed?.length) throw new Error('Expected confirmed draft')
            const job={id:'job',scan_id:'scan',scan_total:rows.length,revision:1,state:'active',offer_to_storage:input.offer_to_storage,total:draft.confirmed.length,total_bytes:50,imported:1,imported_bytes:25,failed:0,canceled:0,stage:'copying',last_error:null}
            sessionStorage.setItem(jobKey,JSON.stringify(job))
            return {kind:'import_status',job,log_path:debug?'fixture-local-copy.json':null}
          }
          if(input.operation==='import_status'){
            const job=readJob()
            if (job && copyComplete) {
              job.state='finished'; job.stage=null; job.imported=2; job.imported_bytes=50
              sessionStorage.setItem(jobKey,JSON.stringify(job))
            }
            return {kind:'import_status',job,log_path:debug&&job?'fixture-local-copy.json':null}
          }
          return {kind:'cancelled'}
        }
        if(name==='import_preview')return {preview:{id:'preview'}}
        if(name==='import_yandex_analyze'){
          const input=args?.input as {artist:string;track?:{title:string}}
          if(!input.track)return {done:true}
          if(input.track.title==='Second'){
            await gate
            // The assistant index can be incomplete, but the exact enabled
            // Monochrome edition still contains this file.
            if (automatic) return {choice:null,partial:true}
          }
          return {choice:{id:input.track.title==='First'?'mc-t-1':'mc-t-2',title:input.track.title,artists:['Artist'],album:'Album',source:'monochrome',duration_ms:125000}}
        }
        if(name==='catalog_discovery'){
          const album={id:'mc-a-1',title:'Album',artist:{id:'mc-b-1',name:'Artist'}}
          const req=args?.request as {id?:string}
          return {albums:[album],tracks:req.id?[{id:'mc-t-2',title:'Second',album,artist:{id:'mc-b-1',name:'Artist'},duration_ms:125000}]:[],partial:false,next_offset:null}
        }
        if(name==='import_metadata_lookup')return {providers:['monochrome'],ai_enabled:automatic}
        if(name==='discovery_track_states')return Object.fromEntries(rows.map((r,i)=>[`mc-t-${i+1}`,{kind:'known',recording:{id:ids[i],title:r.tags.title,artists:[{id:'artist',name:'Artist'}],duration_ms:125000,version_kind:'original',metadata:{album_title:'Album'}}}]))
        if(name==='catalog_page'||name==='playlist_page'||name==='recommendations')return {items:[],next_cursor:null}
        if(name==='download_list'||name==='download_queue'||name==='followed_artists'||name==='saved_albums')return []
        return null
      },
      transformCallback(){return 0},
    })
  }, { automatic, theme, debug: automatic && width === 1360 })
  await page.goto('/#/settings/transfer')
  await page.getByRole('button',{name:'Локальное аудио',exact:true}).click()
  await page.getByRole('button',{name:'Выбрать папки'}).click()
  if (automatic) {
    await expect(page.getByRole('heading',{name:'Найдено файлов: 3'})).toBeVisible()
    await expect(page.getByRole('button',{name:'Начать импорт',exact:true})).toBeEnabled()
    expect(await page.evaluate(()=>Reflect.get(window,'fileCalls').some((c:{args?:{request?:{operation?:string}}})=>c.args?.request?.operation==='start_import'))).toBe(false)
    await page.getByRole('heading',{name:'Найдено файлов: 3'}).scrollIntoViewIfNeeded()
    await page.screenshot({path:info.outputPath('local-ai-ready.png')})
    await page.getByRole('switch',{name:'Отправить импортированные копии в Storage'}).click()
    await page.getByRole('button',{name:'Начать импорт',exact:true}).click()
  } else await page.getByRole('button',{name:'Сопоставить треки'}).click()
  await expect(page.getByText('Ищу трек: Second',{exact:true})).toBeVisible()
  await page.screenshot({path:info.outputPath('local-ai-progress.png'),fullPage:true})
  await page.evaluate(() => { location.hash = '#/settings' })
  await expect(page.getByText('Ищу трек: Second',{exact:true})).toHaveCount(0)
  await page.evaluate(() => { location.hash = '#/settings/transfer' })
  await expect(page.getByText('Ищу трек: Second',{exact:true})).toBeVisible()
  expect(await page.evaluate(() => Reflect.get(window,'fileCalls').filter((c:{args?:{request?:{operation?:string}}})=>c.args?.request?.operation==='pick'))).toHaveLength(1)
  await page.getByRole('button',{name:'Файл или текст',exact:true}).click()
  await expect(page.getByText('Ищу трек: Second',{exact:true})).toHaveCount(0)
  if (automatic) {
    // The automatic flow must dispatch the authorized copy even when the import view is gone.
    await page.evaluate(() => { location.hash = '#/settings' })
    await expect(page.getByRole('button',{name:'Локальное аудио',exact:true})).toHaveCount(0)
  }
  await page.evaluate(()=>Reflect.get(window,'finishFileAi')())
  if (automatic) {
    await expect.poll(() => page.evaluate(() => Reflect.get(window,'fileCalls').filter((c:{args?:{request?:{operation?:string}}})=>c.args?.request?.operation==='start_import').length)).toBe(1)
    await page.evaluate(() => { location.hash = '#/settings/transfer' })
  }
  await page.getByRole('button',{name:'Локальное аудио',exact:true}).click()
  if (automatic) {
    await expect(page.getByText('Импортировано 1 из 3',{exact:true})).toBeVisible()
    await expect(page.getByText('Предпросмотр массового импорта',{exact:true})).toHaveCount(0)
    await expect(page.getByText('Не сопоставлено или пропущено до копирования: 1',{exact:true})).toBeVisible()
    await page.screenshot({path:info.outputPath('local-ai-copying.png')})
    await page.evaluate(()=>Reflect.get(window,'finishFileCopy')())
    await expect(page.getByText('Завершено с пропущенными файлами',{exact:true})).toBeVisible()
    await expect(page.getByText('Импортировано 2 из 3',{exact:true})).toBeVisible()
    if (width === 1360) {
      await expect(page.getByText('Журнал анализа: fixture-local-scan.json')).toBeVisible()
      await expect(page.getByText('Журнал копирования: fixture-local-copy.json')).toBeVisible()
    } else await expect(page.getByText(/Журнал анализа|Журнал копирования/)).toHaveCount(0)
    await page.screenshot({path:info.outputPath('local-ai-finished.png')})
    const calls = await page.evaluate(()=>Reflect.get(window,'fileCalls'))
    const updates = calls.filter((c:{args?:{request?:{operation?:string;rows?:unknown[];phase?:string}}})=>c.args?.request?.operation==='diagnostics' && (c.args.request.rows?.length || c.args.request.phase))
    if (width === 1360) {
      expect(updates.some((c:{args:{request:{rows?:{index:number;state:string;events:{code:string}[]}[]}}})=>c.args.request.rows?.some(row=>row.index===1 && row.state==='unique' && row.events.some(event=>event.code==='ALBUM_MATCH_ACCEPTED'||event.code==='FALLBACK_ACCEPTED')))).toBe(true)
      expect(updates.some((c:{args:{request:{phase?:string}}})=>c.args.request.phase==='analyzed')).toBe(true)
    } else expect(updates).toHaveLength(0)
    expect(calls.filter((c:{args?:{request?:{operation?:string}}})=>c.args?.request?.operation==='start_import')).toHaveLength(1)
    expect(calls.find((c:{args?:{request?:{operation?:string}}})=>c.args?.request?.operation==='start_import').args.request.offer_to_storage).toBe(true)
    expect(calls.filter((c:{name:string;args?:{input?:{track?:unknown}}})=>c.name==='import_yandex_analyze'&&!c.args?.input?.track)).toHaveLength(1)
    await page.reload()
    await page.getByRole('button',{name:'Локальное аудио',exact:true}).click()
    await expect(page.getByText('Импортировано 2 из 3',{exact:true})).toBeVisible()
    await expect(page.getByRole('button',{name:'Начать импорт',exact:true})).toHaveCount(0)
  } else {
    await page.getByRole('button',{name:'Предпросмотр массового импорта',exact:true}).click()
    await expect(page.getByText('Выбрано для импорта: 2',{exact:true})).toBeVisible()
    await page.screenshot({path:info.outputPath('local-ai-review.png'),fullPage:true})
  }
  if (!automatic) {
    const calls=await page.evaluate(()=>Reflect.get(window,'fileCalls'))
    expect(calls.filter((c:{name:string;args?:{input?:{track?:unknown}}})=>c.name==='import_yandex_analyze'&&!c.args?.input?.track)).toHaveLength(1)
    expect(calls.some((c:{name:string;args?:{request?:{operation?:string}}})=>c.name==='import_confirm'||c.args?.request?.operation==='start_import')).toBe(false)
  }
})
}
