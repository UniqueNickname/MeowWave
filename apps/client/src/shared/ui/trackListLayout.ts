import type { InjectionKey, Ref } from 'vue'

export const trackListHideAlbum: InjectionKey<Readonly<Ref<boolean>>> = Symbol('track-list-hide-album')
