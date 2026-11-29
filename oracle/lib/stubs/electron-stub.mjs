// Stand-in for the 'electron' package. Only reachable (transitively) via
// apps/desktop/electron/storage.ts, which we normally replace wholesale with
// storage-stub.mjs — kept as a defensive fallback for any other module-scope
// `from 'electron'` import elsewhere in a future import graph.
export const app = {
  getPath: () => '/tmp/cipherline-oracle-unused-userdata',
  getAppPath: () => '/tmp/cipherline-oracle-unused-app',
};
export const safeStorage = {
  isEncryptionAvailable: () => false,
  encryptString: (s) => Buffer.from(String(s), 'utf8'),
  decryptString: (b) => Buffer.from(b).toString('utf8'),
};
export const dialog = {
  showMessageBoxSync: () => 0,
  showMessageBox: async () => ({ response: 0 }),
};
export const ipcMain = { handle: () => {}, on: () => {}, removeHandler: () => {} };
export class BrowserWindow {}
export default { app, safeStorage, dialog, ipcMain, BrowserWindow };
