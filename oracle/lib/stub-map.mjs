// Which specific relative/bare imports get redirected to a stand-in module,
// and why. Everything not listed here resolves to the REAL repo source file.
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));

const STUBS = {
  electron: path.join(HERE, 'stubs', 'electron-stub.mjs'),
  storage: path.join(HERE, 'stubs', 'storage-stub.mjs'),
  secureLocalStore: path.join(HERE, 'stubs', 'secureLocalStore-stub.mjs'),
  messageStore: path.join(HERE, 'stubs', 'messageStore-stub.mjs'),
  backupRegistry: path.join(HERE, 'stubs', 'backupRegistry-stub.mjs'),
};

const ELECTRON_DIR = '/apps/desktop/electron/';
const CRYPTO_TS = '/apps/desktop/src/utils/crypto.ts';
const KEY_VERIFICATION_TS = '/apps/desktop/src/utils/keyVerification.ts';

/**
 * @param {string} specifier
 * @param {string} parentURL
 * @returns {string|null} absolute path to a stub file, or null to resolve normally
 */
export function STUB_MAP(specifier, parentURL) {
  if (specifier === 'electron') return STUBS.electron;

  if (specifier === './storage' && parentURL.includes(ELECTRON_DIR)) {
    return STUBS.storage;
  }

  if (parentURL.endsWith(CRYPTO_TS)) {
    // crypto.ts (apps/desktop/src/utils/crypto.ts) pulls in three modules
    // ONLY used by exportLocalHistory()/importLocalHistory() (full backup
    // vault export/import) — DOM/IndexedDB/Electron-IPC bound, and NOT
    // exercised by the oracle (file-crypto.json only drives the WebCrypto
    // blob/backup primitives). Stubbed so the module graph loads; every stub
    // throws loudly if the oracle ever accidentally calls into it for real.
    if (specifier === './secureLocalStore') return STUBS.secureLocalStore;
    if (specifier === './messageStore') return STUBS.messageStore;
    if (specifier === '../services/backupRegistry') return STUBS.backupRegistry;
  }

  if (parentURL.endsWith(KEY_VERIFICATION_TS) && specifier === './secureLocalStore') {
    // keyVerification.ts (the desktop pin store) persists through secureLocalStore — an
    // IndexedDB/DOM-bound module. The safety-number-embed generator only reaches it
    // transitively (safetyNumberEmbed.ts -> contactTrust.ts -> senderTrust.ts ->
    // keyVerification.ts, for `isWarnable`) and never reads or writes a pin, so the stub
    // (empty reads, throwing writes) is exactly right: a real call would fail loudly.
    return STUBS.secureLocalStore;
  }

  return null;
}
