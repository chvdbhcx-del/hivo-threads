// A SOCKS5 proxy with a login for the Windows check in CI: node tools/socks5-test.mjs <port> <login> <password> <log>
// Writes «OK host:port» for every connection it opened and «BAD LOGIN» for a wrong login.
import net from 'node:net'; import fs from 'node:fs';
const [port, login, password, log] = process.argv.slice(2);
const note = (t) => fs.appendFileSync(log, t + '\n');
const read = (s) => new Promise((ok, no) => { s.once('data', ok); s.once('close', () => no(new Error('closed'))); s.once('error', no); });
net.createServer(async (c) => {
  c.on('error', () => {});
  try {
    const hello = await read(c);
    if (hello[0] !== 5 || !hello.subarray(2).includes(2)) { note('NO LOGIN OFFERED'); c.end(Buffer.from([5, 0xff])); return; }
    c.write(Buffer.from([5, 2]));
    const a = await read(c); const u = a.subarray(2, 2 + a[1]).toString(); const p = a.subarray(3 + a[1]).toString();
    if (u !== login || p !== password) { note('BAD LOGIN'); c.end(Buffer.from([1, 1])); return; }
    c.write(Buffer.from([1, 0]));
    const r = await read(c);
    const n = r[4];
    const host = r[3] === 3 ? r.subarray(5, 5 + n).toString() : r[3] === 1 ? r.subarray(4, 8).join('.') : null;
    const to = r[3] === 3 ? r.readUInt16BE(5 + n) : r[3] === 1 ? r.readUInt16BE(8) : 0;
    if (r[1] !== 1 || !host) { c.end(Buffer.from([5, 7, 0, 1, 0, 0, 0, 0, 0, 0])); return; }
    const s = net.connect(to, host, () => { note(`OK ${host}:${to}`); c.write(Buffer.from([5, 0, 0, 1, 0, 0, 0, 0, 0, 0])); s.pipe(c); c.pipe(s); });
    s.on('error', () => { note(`FAIL ${host}:${to}`); c.destroy(); }); c.on('close', () => s.destroy());
  } catch { c.destroy(); }
}).listen(+port, '127.0.0.1');
