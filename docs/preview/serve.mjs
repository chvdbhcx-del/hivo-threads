// Static server for the previews: /ui/* -> desktop/ui, everything else -> docs/preview. Every page gets mock.js.
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url';
const here = path.dirname(fileURLToPath(import.meta.url));
const ui = path.resolve(here, '../../desktop/ui');
const types = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.png': 'image/png', '.woff2': 'font/woff2' };
export function serve(port = 0) {
  return new Promise((res) => {
    const srv = http.createServer((q, r) => {
      const p = decodeURIComponent(new URL(q.url, 'http://x').pathname);
      const f = p.startsWith('/ui/') ? path.join(ui, p.slice(4)) : path.join(here, p === '/' ? 'shell.html' : p.slice(1));
      if (!f.startsWith(ui) && !f.startsWith(here)) { r.writeHead(403).end(); return; }
      fs.readFile(f, (e, d) => {
        if (e) { r.writeHead(404).end(); return; }
        const ext = path.extname(f);
        if (ext === '.html') d = Buffer.from(String(d).replace('<head>', '<head><script src="/mock.js"></script>'));
        r.writeHead(200, { 'content-type': types[ext] || 'application/octet-stream' }).end(d);
      });
    }).listen(port, '127.0.0.1', () => res(srv));
  });
}
