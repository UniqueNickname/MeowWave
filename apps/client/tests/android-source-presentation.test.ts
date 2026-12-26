import type { AndroidAudioSourceSettings } from '../src/shared/platform'
import { describe, expect, it } from 'vitest'
import { moveAndroidSource } from '../src/pages/android-foundation/model/androidSourcePresentation'
import { androidAudioSources } from '../src/shared/platform'

describe('android source choice ordering',()=>{
  it('moves an enabled source and orders only enabled IDs without mutation',()=>{
    const original:AndroidAudioSourceSettings={inherit_server:false,order:[...androidAudioSources],enabled:['monochrome','youtube']}
    const next=moveAndroidSource(original,'youtube',0)
    expect(next.order).toEqual(['youtube',...androidAudioSources.filter(id=>id!=='youtube')])
    expect(next.enabled).toEqual(['youtube','monochrome'])
    expect(original.order).toEqual(androidAudioSources)
    expect(moveAndroidSource(original,'youtube',99)).toBe(original)
  })
})
