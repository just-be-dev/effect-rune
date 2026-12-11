// Porffor host: a JS stand-in for the bridge effect-rune-js installs. Commits stay in JS
// (no Rust decode), so the bench measures only the engine running Effect + the adapter.
globalThis.__T0 = performance.now();
globalThis.__commits = [];
globalThis.__onCommit = null;
globalThis.__firstCommitAt = -1;
globalThis.__rune = {
  native: true,
  hello(h) {},
  commit(c) {
    if (__firstCommitAt < 0) __firstCommitAt = performance.now();
    __commits.push(c);
    const f = __onCommit; __onCommit = null; if (f) f(c);
  },
  call(name, args, done) { return 0; }, cancelCall() {},
  openStream() { return 0; }, pullStream() { return { items: [] }; }, closeStream() {},
  setLive() {}, dispatch: undefined, close: undefined, hot: undefined,
};
