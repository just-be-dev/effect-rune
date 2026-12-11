// Mount, then N sequential presses of "increment" (dispatch -> commit), then close.
(function () {
  const N = globalThis.__N || 200;
  const findKey = (key) => {
    for (const c of __commits) for (const n of c.upsert || []) if (n.key === key) return n.id;
  };
  const countText = () => {
    let t;
    const id = findKey("count");
    for (const c of __commits) for (const n of c.upsert || []) if (n.id === id + 1 && n.text !== undefined) t = n.text;
    return t;
  };
  const lat = [];
  let id = 1000, node;
  const one = () => {
    const t = performance.now();
    __onCommit = () => {
      lat.push(performance.now() - t);
      if (lat.length < N) Promise.resolve().then(one); else finish();
    };
    __rune.dispatch({ id: id++, node, name: "press", payload: null, rev: 0 });
  };
  const finish = () => {
    lat.sort((a, b) => a - b);
    const q = (p) => lat[Math.min(lat.length - 1, Math.floor(p * lat.length))] * 1000;
    console.log("mount_ms " + (__firstCommitAt - __T0).toFixed(2));
    console.log("press_us median " + q(0.5).toFixed(0) + " p99 " + q(0.99).toFixed(0) + " n " + lat.length);
    console.log("count " + countText());
    __rune.close().then(() => console.log("closed"));
  };
  const begin = () => { node = findKey("increment"); Promise.resolve().then(one); };
  if (__commits.length > 0) setTimeout(begin, 0); else __onCommit = begin;
})();
