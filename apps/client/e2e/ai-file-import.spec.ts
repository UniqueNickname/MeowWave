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

test('folder matching preselects AI-resolved recordings but never copies without confirmation', async ({ page }, info) => {
  await page.setViewportSize({ width: 530, height: 1000 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale','ru')
    localStorage.setItem('meowwave.theme','light')
    Reflect.set(window,'isTauri',true)
    const calls: {name:string; args?:Record<string,unknown>}[] = []
    Reflect.set(window,'fileCalls',calls)
    const ids = ['b8b1ec13-df83-4ed4-9aab-f5bcd323a187','b8b1ec13-df83-4ed4-9aab-f5bcd323a188']
    const row = (title: string) => ({ name:'private.flac',file:{bytes:25,sha256:'a'.repeat(64)},modified_ms:1,
      tags:{title,album:'Album',artists:['Artist'],album_artists:[],composers:[],disc:1,track:1,duration_ms:125000,mbid:null,isrc:null,cover:null},sidecars:[],issues:[] })
    const rows = [row('First'),row('Second')]
    const draft = {revision:0,origin:null,confirmed:null,decisions:{} as Record<string,unknown>}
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
          const input=args?.request as {operation:string;indices?:number[];edit?:{kind:string;choices:{index:number;choice:unknown}[]}}
          if(input.operation==='resume')return {kind:'cancelled'}
          if(input.operation==='pick')return {kind:'started',id:'scan'}
          if(input.operation==='page')return {kind:'page',items:rows,offset:0,total:rows.length,end:'completed'}
          if(input.operation==='evidence')return {kind:'evidence',items:[]}
          if(input.operation==='review')return {kind:'review',draft,rows:['ready','ready']}
          if(input.operation==='review_rows')return {kind:'review_rows',items:input.indices!.map(i=>rows[i])}
          if(input.operation==='review_edit'&&input.edit?.kind==='accept'){
            for(const {index,choice} of input.edit.choices) draft.decisions[index]={choice,origin:{kind:'batch'},excluded:false}
            draft.revision++
            return {kind:'review',draft,rows:['ready','ready']}
          }
          if(input.operation==='import_status')return {kind:'import_status',job:null}
          return {kind:'cancelled'}
        }
        if(name==='import_preview')return {preview:{id:'preview'}}
        if(name==='import_yandex_analyze'){
          const input=args?.input as {artist:string;track?:{title:string}}
          if(!input.track)return {done:true}
          if(input.track.title==='Second')await gate
          return {choice:{id:input.track.title==='First'?'mc-t-1':'mc-t-2',title:input.track.title,artists:['Artist'],album:'Album',source:'monochrome',duration_ms:125000}}
        }
        if(name==='import_metadata_lookup')return {providers:['monochrome']}
        if(name==='discovery_track_states')return Object.fromEntries(rows.map((r,i)=>[`mc-t-${i+1}`,{kind:'known',recording:{id:ids[i],title:r.tags.title,artists:[{id:'artist',name:'Artist'}],duration_ms:125000,version_kind:'original',metadata:{album_title:'Album'}}}]))
        if(name==='catalog_page'||name==='playlist_page'||name==='recommendations')return {items:[],next_cursor:null}
        if(name==='download_list'||name==='download_queue'||name==='followed_artists'||name==='saved_albums')return []
        return null
      },
      transformCallback(){return 0},
    })
  })
  await page.goto('/#/settings/transfer')
  await page.getByRole('button',{name:'Локальное аудио',exact:true}).click()
  await page.getByRole('button',{name:'Выбрать папки'}).click()
  await page.getByRole('button',{name:'Сопоставить треки'}).click()
  await expect(page.getByText('Ищу трек: Second',{exact:true})).toBeVisible()
  await page.screenshot({path:info.outputPath('local-ai-progress.png'),fullPage:true})
  await page.evaluate(()=>Reflect.get(window,'finishFileAi')())
  await page.getByRole('button',{name:'Предпросмотр массового импорта',exact:true}).click()
  await expect(page.getByText('Выбрано для импорта: 2',{exact:true})).toBeVisible()
  await page.screenshot({path:info.outputPath('local-ai-review.png'),fullPage:true})
  const calls=await page.evaluate(()=>Reflect.get(window,'fileCalls'))
  expect(calls.filter((c:{name:string;args?:{input?:{track?:unknown}}})=>c.name==='import_yandex_analyze'&&!c.args?.input?.track)).toHaveLength(1)
  expect(calls.some((c:{name:string;args?:{request?:{operation?:string}}})=>c.name==='import_confirm'||c.args?.request?.operation==='start_import')).toBe(false)
})
