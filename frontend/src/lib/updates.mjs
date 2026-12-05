/*
 * Which app-update UI Settings shows. A normal build asks Tauri's signed
 * updater; a Flatpak is updated by Flatpak itself, so the app only explains
 * that. Pure, so `node --test` imports it without a DOM.
 */

/** The bootstrap's `install_kind` -> the update UI to show. */
export function updatesView(installKind) {
  return installKind === 'flatpak' ? 'flatpak' : 'standard';
}
