export type WorkspaceSection = 'catalog' | 'settings' | 'general-settings' | 'source-settings' | 'central-source-settings' | 'storage-settings' | 'recommendation-settings' | 'account' | 'import' | 'downloads' | 'radio' | 'history' | 'frequent' | LibrarySection

export function isSettingsSection(section: WorkspaceSection) {
  return ['settings', 'general-settings', 'source-settings', 'central-source-settings', 'storage-settings', 'recommendation-settings', 'account', 'import'].includes(section)
}

export type LibrarySection = 'library' | 'library-playlists' | 'library-albums' | 'library-artists'

export function isLibrarySection(section: WorkspaceSection): section is LibrarySection {
  return section === 'library' || section === 'library-playlists' || section === 'library-albums' || section === 'library-artists'
}
