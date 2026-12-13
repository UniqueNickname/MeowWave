import { shallowRef } from 'vue'

interface BackfillActivity {
  profile: string
  recordingId: string
}

export const lyricsBackfillActivity = shallowRef<BackfillActivity>()
