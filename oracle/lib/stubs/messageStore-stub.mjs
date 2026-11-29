// See secureLocalStore-stub.mjs — same reasoning, unused by the oracle.
export async function loadAll() { return {}; }
export function replaceAll() { throw new Error('[oracle stub] messageStore.replaceAll should never be called'); }
export function clearAll() { throw new Error('[oracle stub] messageStore.clearAll should never be called'); }
