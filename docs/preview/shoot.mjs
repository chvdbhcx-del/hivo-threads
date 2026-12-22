// Usage: node docs/preview/shoot.mjs [outdir] [name...]     (needs Playwright)
// Renders the Hivo Threads window (rail + account page or settings) with a mocked app and made-up data, for README.
import { createRequire } from 'node:module'; import fs from 'node:fs'; import path from 'node:path'; import { fileURLToPath } from 'node:url';
import { serve } from './serve.mjs';
const { chromium } = createRequire(import.meta.url)('playwright');
const here = path.dirname(fileURLToPath(import.meta.url));
const out = process.argv[2] || path.join(here, '../screens'); fs.mkdirSync(out, { recursive: true });
const PROXY = 'socks5://login:password@45.10.22.7:1080';
// s = the mock's scenario; do = steps in the right pane: [css, text to type or nothing to click]; el = scrolled to
const ALL = {
  'desktop-main': { s: 'main-group' },
  'desktop-main-dark': { s: 'main-group', dark: true },
  'desktop-welcome': { s: 'settings-empty' },
  'desktop-welcome-dark': { s: 'settings-empty', dark: true },
  'desktop-add-account': { s: 'settings-net', do: [['#add'], ['#addForm .add-name', 'Магазин 2'], ['#addForm .net-kind >> nth=2'], ['#addForm .net-field', PROXY]], el: '#addForm' },
  'desktop-proxy': { s: 'settings-net', el: '#net' },
  'desktop-proxy-dark': { s: 'settings-net', el: '#net', dark: true },
  'desktop-pool': { s: 'settings-pool', el: '#pool' },
  'desktop-settings': { s: 'settings-group' },
  'desktop-groups': { s: 'settings-group', el: '#groupsCard' },
  'desktop-quiet': { s: 'settings-quiet', el: '#generalCard' },
  'desktop-sleep': { s: 'settings', el: '#sleepCard', dark: true },
  'desktop-lock': { s: 'main-lock', lock: true },
  'desktop-switch': { s: 'settings-group', sw: 'ма' },
  'desktop-backup': { s: 'settings', el: '#backup' },
  'desktop-many-dark': { s: 'many', dark: true },
  'small-main': { s: 'main', w: 600, h: 440 },
  'small-settings': { s: 'settings-net', w: 600, h: 440, el: '#net' },
  'update': { s: 'main-update' },
};
const pick = process.argv.length > 3 ? process.argv.slice(3) : Object.keys(ALL).filter((k) => k.startsWith('desktop-'));
const srv = await serve(); const base = `http://127.0.0.1:${srv.address().port}`;
const browser = await chromium.launch();
await Promise.all(pick.map(async (name) => {
  const c = ALL[name];
  const ctx = await browser.newContext({ viewport: { width: c.w || 1440, height: c.h || 900 }, colorScheme: c.dark ? 'dark' : 'light', deviceScaleFactor: 2, reducedMotion: 'reduce', locale: 'ru-RU' });
  const page = await ctx.newPage(); const errs = [];
  page.on('pageerror', (e) => errs.push(String(e))); page.on('console', (m) => m.type() === 'error' && errs.push(m.text()));
  await page.goto(c.lock ? `${base}/ui/lock.html?s=${c.s}` : `${base}/?s=${c.s}`); await page.waitForTimeout(900);
  const pane = page.frameLocator('#pane');
  for (const [css, text] of c.do || []) { const l = pane.locator(css).first(); if (text) await l.fill(text); else await l.click(); await page.waitForTimeout(600); }
  if (c.el) await pane.locator(c.el).evaluate((el) => el.scrollIntoView());
  if (c.sw) { await pane.locator('body').evaluate(() => { window.hvSwitcher(false); }); await page.waitForTimeout(300); await page.keyboard.type(c.sw); }
  await page.mouse.move(0, 0); await page.waitForTimeout(500);
  await page.screenshot({ path: `${out}/${name}.png` });
  if (errs.length) console.log(name, 'ERRORS:', errs.join(' | '));
  await ctx.close();
}));
await browser.close(); srv.close(); console.log('ok', pick.length, '->', out);
