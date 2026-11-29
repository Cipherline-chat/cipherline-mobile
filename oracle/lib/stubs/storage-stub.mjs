// Drop-in replacement for apps/desktop/electron/storage.ts's `secureStore`
// singleton. Real storage.ts wraps values with an OS-keystore-wrapped AES key
// (Electron safeStorage) purely for AT-REST protection on disk — that
// wrapping layer is orthogonal to the E2EE algorithms under test here (it
// never touches the plaintext values e2ee-engine.ts/signal-identity.ts/
// channel-keys.ts compute), so this stub just holds the same plaintext
// strings in memory instead of encrypting them to a JSON file.
//
// MULTI-DEVICE SUPPORT: e2ee-engine.ts / signal-identity.ts / channel-keys.ts
// all import the ONE `secureStore` singleton, exactly like they would inside
// a single real Electron process (one secure store per installation). To
// simulate several independent devices/identities in a single oracle process
// we keep one Map per "device" name and let the oracle script switch the
// active device with __useDevice() before calling into any of those modules.
const profiles = new Map();
let current = '__default__';

function activeMap() {
  if (!profiles.has(current)) profiles.set(current, new Map());
  return profiles.get(current);
}

class FakeSecureStore {
  async initialize() {}
  status() { return 'ok'; }
  isLocked() { return false; }
  getMasterKeyB64() { return null; }
  get(key) {
    const m = activeMap();
    return m.has(key) ? m.get(key) : null;
  }
  set(key, value) { activeMap().set(key, String(value)); }
  setMany(entries) {
    const m = activeMap();
    for (const [k, v] of Object.entries(entries)) m.set(k, String(v));
  }
  delete(key) { activeMap().delete(key); }
  // Write-behind variants (desktop storage.ts, 2026-10): durability is irrelevant in memory.
  setDeferred(key, value) { this.set(key, value); }
  deleteDeferred(key) { this.delete(key); }
  hasPendingWrites() { return false; }
  async whenDurable() {}
  async flush() {}
  keys() { return [...activeMap().keys()]; }
}

export const secureStore = new FakeSecureStore();

export function __useDevice(name) { current = name; }
export function __currentDevice() { return current; }
export function __dumpDevice(name = current) { return Object.fromEntries(profiles.get(name) ?? []); }
export function __resetDevice(name = current) { profiles.set(name, new Map()); }
