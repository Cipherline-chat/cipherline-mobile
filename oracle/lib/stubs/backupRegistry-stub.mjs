// See secureLocalStore-stub.mjs — same reasoning, unused by the oracle.
export function collectIncludedKv() { return {}; }
export function applyIncludedKv() { throw new Error('[oracle stub] backupRegistry.applyIncludedKv should never be called'); }
export function repairSoundPaths(prefs) { return { changed: false, prefs }; }
export const APP_PREF_KEYS = [];
export const BACKUP_RESTORED_EVENT = 'cipherline:backup-restored';
export function dropShadowingRailLayout(kv) { return kv; }
export function ownedCustomSounds() { return []; }
export function isCustomSoundName() { return false; }
export const CUSTOM_SOUND_MAX_BYTES = 0;
export const CUSTOM_SOUND_TRANSFER_MAX = 0;
