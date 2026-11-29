// apps/desktop/src/utils/crypto.ts and backupContainer.ts run in the
// renderer (browser-like) and reference `window.crypto`/`window.btoa`/
// `window.atob`. Node 22 already has global `crypto` (WebCrypto),
// `btoa`/`atob`. We only need to alias `window` -> globalThis so
// `window.crypto.subtle`, `window.btoa`, `window.atob` resolve. No
// electronAPI is provided — code paths that check `window.electronAPI?.x`
// correctly no-op (optional chaining) since it's undefined, matching a
// browser tab / a non-Electron renderer, which is fine for every function
// the oracle actually calls.
if (typeof globalThis.window === 'undefined') {
  globalThis.window = globalThis;
}
