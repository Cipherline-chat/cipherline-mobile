// crypto.ts imports this only for exportLocalHistory()/importLocalHistory(),
// neither of which the oracle calls (see stub-map.mjs). Stub exists purely so
// the module graph loads; any real call throws loudly rather than lying.
function unused(name) {
  return () => { throw new Error(`[oracle stub] secureLocalStore.${name}() should never be called by the oracle`); };
}
class StubSecureLocalStore {
  get length() { return 0; }
  key() { return null; }
  getItem() { return null; }
}
StubSecureLocalStore.prototype.setItem = unused('setItem');
StubSecureLocalStore.prototype.removeItem = unused('removeItem');
StubSecureLocalStore.prototype.clear = unused('clear');
const secureLocalStore = new StubSecureLocalStore();
export default secureLocalStore;
export { secureLocalStore };
