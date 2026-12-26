import { expect,test } from '@playwright/test'

for(const fixture of [{width:390,height:844,locale:'ru',settings:'Настройки',sources:'Источники',inherit:'Настройки сервера',save:'Сохранить',saved:'Сохранено на устройстве',blocked:'Сервер запрещает',diagnostics:'Диагностика',accepted:'Запрос принят сервером',move:'Переместить YouTube',back:'Назад'},{width:320,height:640,locale:'en',settings:'Settings',sources:'Sources',inherit:'Server settings',save:'Save',saved:'Saved on device',blocked:'Blocked by server',diagnostics:'Diagnostics',accepted:'Request accepted by server',move:'Move YouTube',back:'Back'}]){
  test(`Android source choices are local and show real server diagnostics (${fixture.locale})`,async({page},info)=>{
    await page.setViewportSize({width:fixture.width,height:fixture.height})
    await page.addInitScript(({locale})=>{
      localStorage.setItem('meowwave.locale',locale)
      Reflect.set(window,'isTauri',true)
      const order=['monochrome','flacora','bandcamp','netease','hitmos_fm','soundcloud','youtube']
      let source_settings={inherit_server:true,order:[...order],enabled:[...order]}
      const calls:unknown[]=[]
      Reflect.set(window,'sourceCalls',calls)
      const playback={loaded:true,queue_id:'q',revision:1,sequence:1,size:0,current:null,position_ms:0,duration_ms:0,playing:false,play_when_ready:false,buffering:false,shuffle:false,repeat:0,error:null,items:[],next_offset:null}
      Reflect.set(window,'__TAURI_INTERNALS__',{
        async invoke(name:string,args:{command?:Record<string,unknown>,request?:Record<string,unknown>}){
          if(name==='native_runtime')return {platform:'android',architecture:'aarch64',version:'0.1.0',capabilities:{}}
          if(name==='android_auth_status')return {state:'signed_in',username:'Listener',server_url:'https://music.example.test/',account_id:'a',server_id:'s',device_id:'d',offline:false,notice:null,must_change_password:false}
          if(name==='android_sync_status'||name==='android_sync_wake')return {state:'ready',recordings:1,playlists:0,likes:0,pending:0,conflicts:0,staged:0}
          if(name==='android_sync_playlist_list')return {items:[],next_offset:null}
          if(name==='android_personal')return {items:[],has_more:false}
          if(name.startsWith('android_playback_'))return playback
          if(name==='android_download_control'){
            const command=args.command!
            if(command.action!=='read')calls.push(command)
            if(command.action==='source_policy')return {version:4,rules:order.map((source,priority)=>({source,operation:'download',enabled:source!=='flacora',priority}))}
            if(command.action==='configure_sources')source_settings={inherit_server:!!command.inherit_server,order:command.order as string[],enabled:command.enabled as string[]}
            return {settings:{auto_liked:false,wifi_only:true,auto_cleanup:true,quota_bytes:5368709120},source_settings,ready_count:0,saved_bytes:0,total:1,next_offset:null,items:[{recording_id:'fixture',title:'Synthetic transfer',artist:'Fixture',state:'waiting_storage',bytes:0,size:0,error:null,mime:null,cover:null,acquisition:{accepted:true,requested_sources:['monochrome'],diagnostics:{submission:{accepted:true,source_preferences:['monochrome'],status:'queued'},status:{job:{status:'running',provider:'monochrome',stage:'downloading',bytes:4096,error_code:null}}},updated_at:1700000000000}}]}
          }
          throw new Error(`unimplemented ${name}`)
        }
      })
    },fixture)
    await page.goto('/')
    await page.getByRole('button',{name:fixture.settings,exact:true}).click()
    await page.getByRole('button',{name:new RegExp(fixture.sources)}).click()
    await expect(page.getByRole('heading',{name:fixture.sources,exact:true})).toBeVisible()
    await expect(page.getByText(fixture.blocked,{exact:true})).toBeVisible()
    await page.getByRole('switch',{name:fixture.inherit,exact:true}).click()
    await page.getByRole('switch',{name:'Flacora',exact:true}).click()
    await page.getByRole('button',{name:fixture.move,exact:true}).press('ArrowUp')
    await page.getByRole('button',{name:fixture.save,exact:true}).click()
    await expect(page.getByText(fixture.saved,{exact:true})).toBeVisible()
    const command=await page.evaluate(()=>Reflect.get(window,'sourceCalls').find((row:{action:string})=>row.action==='configure_sources'))
    expect(command).toEqual({action:'configure_sources',inherit_server:false,order:['monochrome','flacora','bandcamp','netease','hitmos_fm','youtube','soundcloud'],enabled:['monochrome','bandcamp','netease','hitmos_fm','youtube','soundcloud']})
    await page.screenshot({path:info.outputPath('mobile-source-preferences.png')})
    await page.getByRole('button',{name:fixture.diagnostics,exact:true}).click()
    await expect(page.getByText(fixture.accepted,{exact:true})).toBeVisible()
    await expect(page.getByText(/Monochrome/).last()).toBeVisible()
    await page.getByRole('button',{name:fixture.back,exact:true}).click()
    await page.getByRole('button',{name:new RegExp(fixture.sources)}).click()
    await expect(page.getByRole('switch',{name:'Flacora',exact:true})).toHaveAttribute('aria-checked','false')
    await expect.poll(()=>page.evaluate(()=>document.documentElement.scrollWidth<=window.innerWidth)).toBe(true)
    expect(await page.evaluate(()=>Reflect.get(window,'sourceCalls').every((row:{action:string})=>['source_policy','configure_sources'].includes(row.action)))).toBe(true)
  })
}
