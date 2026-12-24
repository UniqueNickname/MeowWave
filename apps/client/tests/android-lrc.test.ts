import { describe, expect, it } from 'vitest'
import { androidCurrentLine, androidLrc } from '../src/pages/android-foundation/model/androidLrc'

describe('android stored LRC',()=>{
  it('uses stable repeated stamps and original/user offsets',()=>{
    const lines=androidLrc('[offset:+100]\n[00:02.03][00:03.4]First\n[00:02.030]Second\n[00:61]Invalid',true)
    expect(lines).toEqual([{time:2130,text:'First'},{time:2130,text:'Second'},{time:3500,text:'First'}])
    expect(androidCurrentLine(lines,2230,100)).toBe(1)
    expect(androidCurrentLine(lines,2029,-100)).toBe(-1)
  })
  it('keeps unsynced text and does not invent timestamps',()=>{
    expect(androidLrc('First\n\nSecond',false)).toEqual([{time:null,text:'First'},{time:null,text:'Second'}])
    expect(androidCurrentLine(androidLrc('First',false),1000,0)).toBe(-1)
  })
})
