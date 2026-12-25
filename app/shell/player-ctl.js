// The probes' client of liascape-player's control socket (LIASCAPE_PLAYER_SOCKET, one JSON request a line):
// `ctlClient().call(cmd, args, timeoutMs)` → the reply's result, a refusal thrown with its code. One socket, opened on the
// first call and again after the player closed it. The verbs: docs/player/modules/ and src/player/src/api/handlers.rs.
const net = require("net");

function ctlClient() {
  let sock = null, buf = "", id = 0;
  const pend = new Map();
  const connect = () => new Promise((res, rej) => {
    const s = net.createConnection(process.env.LIASCAPE_PLAYER_SOCKET, () => { sock = s; buf = ""; res(); });
    s.setEncoding("utf8");
    s.on("error", (e) => { if (!sock) rej(e); });
    s.on("close", () => { if (sock === s) sock = null; for (const p of pend.values()) p.rej(new Error("ctl closed")); pend.clear(); });
    s.on("data", (d) => {
      buf += d; let i;
      while ((i = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, i); buf = buf.slice(i + 1);
        let m; try { m = JSON.parse(line); } catch { continue; }
        const p = m.id != null && pend.get(m.id);
        if (p) { pend.delete(m.id); m.ok ? p.res(m.result) : p.rej(Object.assign(new Error(m.error?.message), m.error)); }
      }
    });
  });
  const call = async (cmd, args = {}, timeout = 4000) => {
    if (!sock) await connect();
    return new Promise((res, rej) => {
      const i = ++id;
      const t = setTimeout(() => { pend.delete(i); rej(new Error(`ctl ${cmd} timed out`)); }, timeout);
      pend.set(i, { res: (v) => { clearTimeout(t); res(v); }, rej: (e) => { clearTimeout(t); rej(e); } });
      sock.write(JSON.stringify({ id: i, cmd, args }) + "\n");
    });
  };
  return { call };
}

module.exports = { ctlClient };
