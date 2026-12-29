(function (code, call) {
  "use strict";
  const logs = [];
  const ask = (name, args) => {
    const r = JSON.parse(call(JSON.stringify({ call: name, args: args })));
    if (r.error !== undefined) throw new Error(name + ": " + r.error);
    return r.ok;
  };
  const ihu = new Proxy({}, { get: (_, name) => (...args) => ask(String(name), args) });
  const text = (x) => (typeof x === "string" ? x : JSON.stringify(x));
  const console = { log: (...a) => { if (logs.length < 200) logs.push(a.map(text).join(" ").slice(0, 2000)); } };
  const spec = ask("__spec", []);
  let done;
  try {
    const result = new Function("ihu", "spec", "console", code)(ihu, spec, console);
    done = { result: result === undefined ? null : result, logs: logs };
  } catch (e) {
    done = { error: String(e && e.message !== undefined ? e.message : e), logs: logs };
  }
  return JSON.stringify(done);
})
