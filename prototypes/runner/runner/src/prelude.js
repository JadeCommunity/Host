(() => {
  const timers = new Map();
  let nextTimer = 1;
  let state = null;
  globalThis.setTimeout = (callback, delay = 0, ...values) => {
    timers.set(nextTimer, { at: Date.now() + Number(delay), run: () => callback(...values) });
    return nextTimer++;
  };
  globalThis.clearTimeout = (identifier) => { timers.delete(identifier); };
  if (typeof globalThis.TextEncoder === "undefined") {
    globalThis.TextEncoder = class { encode(text = "") { return Uint8Array.from(unescape(encodeURIComponent(text)), (c) => c.charCodeAt(0)); } };
    globalThis.TextDecoder = class { decode(bytes = new Uint8Array()) { return decodeURIComponent(escape(String.fromCharCode(...bytes))); } };
  }
  globalThis.__start = (name, payload) => {
    state = null;
    Promise.resolve().then(() => globalThis.plugin.handle(name, payload)).then(
      (value) => { state = ["ok", String(value)]; },
      (error) => { state = ["error", String(error?.message ?? error)]; },
    );
  };
  globalThis.__state = () => state;
  // Runs the timers that are due. Gives the wait until the next one, or -1.
  globalThis.__timers = () => {
    const now = Date.now();
    for (const [identifier, timer] of [...timers]) if (timer.at <= now) { timers.delete(identifier); timer.run(); return 0; }
    return timers.size === 0 ? -1 : Math.max(1, Math.min(...[...timers.values()].map((timer) => timer.at)) - now);
  };
})();
