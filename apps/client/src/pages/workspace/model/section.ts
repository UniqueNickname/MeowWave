export type WorkspaceSection = 'catalog' | 'settings' | 'general-settings' | 'storage-settings' | 'account' | 'import' | 'downloads'

export function isSettingsSection(section: WorkspaceSection) {
  return ['settings', 'general-settings', 'storage-settings', 'account', 'import'].includes(section)
}
