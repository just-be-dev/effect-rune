// rquickjs host: the same stand-in, shaped as the `__rune_host` the real prelude.js wraps.
const now = __now; // the prelude deletes __now
globalThis.__T0 = now();
globalThis.__commits = [];
globalThis.__onCommit = null;
globalThis.__firstCommitAt = -1;
globalThis.__rune_host = {
  hello(h) {},
  commit(c) {
    if (__firstCommitAt < 0) __firstCommitAt = now();
    __commits.push(c);
    const f = __onCommit; __onCommit = null; if (f) f(c);
  },
  call(name, args) { return 0; }, cancel() {}, live() {},
  streamOpen() { return 0; }, streamPull() { return { items: [] }; }, streamClose() {},
};
