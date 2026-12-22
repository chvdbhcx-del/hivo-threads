// Mock of the Tauri IPC for UI previews (tools/preview). Injected into every frame; state lives in
// the top frame so the rail and the right pane see the same snapshot, like in the real app.
(() => {
  const top = window.top;
  if (window === top) {
    const now = Math.floor(Date.now() / 1000);
    const scen = new URLSearchParams(location.search).get('s') || 'main';
    const base = [
      { id: 'a1', name: 'Работа', color: '#e5574d', unread: 3 },
      { id: 'a2', name: 'Личный', color: '#2a9df4', unread: 0, keep_awake: true },
      { id: 'a3', name: 'Магазин', color: '#22b07d', unread: 12, asleep: true, checked_at: now - 600 },
      { id: 'a4', name: 'Поддержка клиентов', color: '#7b61ff', unread: 0, checking: true },
      { id: 'a5', name: 'Семья', color: '#f7891f', unread: 128, asleep: true, checked_at: now - 3000 },
    ];
    let accounts = base.map((a) => ({ unread: 0, asleep: false, checking: false, keep_awake: false, checked_at: 0, ...a }));
    if (scen === 'many') for (let i = 6; i <= 16; i++) accounts.push({ id: 'a' + i, name: 'Аккаунт ' + i, color: ['#00a7b5', '#d1499b', '#8a6a4f'][i % 3], unread: i % 4 ? 0 : i, asleep: i % 2 === 0, checking: false, keep_awake: false, checked_at: now - 900 });
    // network: the app through a proxy; accounts: a tunnel that works, one connecting, one failed, one straight
    const D = { kind: 'direct', label: '', login: false };
    const appNet = /net/.test(scen) ? { kind: 'proxy', label: 'socks5://45.10.22.7:1080', login: true } : D;
    accounts.forEach((a) => { a.net = null; a.net_now = appNet; a.net_waiting = false; a.net_restart = false; });
    if (/net/.test(scen)) {
      const wg = (label) => ({ kind: 'wg', label, login: false });
      accounts[0].net = accounts[0].net_now = wg('185.12.40.7:51820');
      accounts[1].net = accounts[1].net_now = wg('nl1.vpn.example:51820');
      accounts[3].net = accounts[3].net_now = wg('203.0.113.9:51820');
      accounts[4].net = accounts[4].net_now = D;
    }
    // «Пул VPN и прокси»: Surfshark configs and a few proxies, four accounts in the pool
    const day = 86400;
    const X = (id, name, kind, country, ip, city) => ({ id, name, kind, label: kind === 'wg' ? name + '.prod.surfshark.com:51820' : name, country, seen: ip ? { ip, country, city, at: now - 3600, error: null } : null, taken_by: null });
    const exits = /pool/.test(scen) ? [
      X('x1', 'de-fra', 'wg', 'de', '185.216.33.104', 'Frankfurt am Main'), X('x2', 'de-ber', 'wg', 'de', '89.36.76.141', 'Berlin'), X('x3', 'de-muc', 'wg', 'de', '149.34.244.67', 'Munich'),
      X('x4', 'de-fra-st001', 'wg', 'de', '217.138.216.45', 'Frankfurt am Main'), X('x5', 'nl-ams', 'wg', 'nl', '81.19.209.12', 'Amsterdam'), X('x6', 'nl-ams-st002', 'wg', 'nl', '146.70.102.9', 'Amsterdam'),
      X('x7', 'pl-waw', 'wg', 'pl', '37.120.211.88', 'Warsaw'), X('x8', 'pl-gdn', 'wg', 'pl', null, ''), X('x9', 'fi-hel', 'wg', 'fi', '196.196.203.20', 'Helsinki'),
      X('x10', 'socks5://194.87.11.20:8000', 'proxy', 'de', '194.87.11.20', 'Düsseldorf'), X('x11', 'socks5://45.130.70.3:8000', 'proxy', 'nl', '45.130.70.3', 'Rotterdam'),
      X('x12', 'http://91.200.14.77:3128', 'proxy', '', null, ''),
    ] : [];
    if (exits.length) exits[11].seen = { ip: '', country: '', city: '', at: now - 600, error: 'выход не отвечает: сайты через него не открываются' };
    const pool = { exits, countries: [], every_days: 7, same_country: true };
    const recount = () => { const m = new Map(); pool.exits.forEach((e) => m.set(e.country || '?', (m.get(e.country || '?') || 0) + 1)); pool.countries = [...m].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0])); };
    recount();
    const badge = (x, since, extra = {}) => { const e = exits.find((v) => v.id === x); e.taken_by = null; return { exit: x, name: e.name, country: e.country, seen: e.seen, since, next: since + 7 * day + 9000, short: null, waiting: null, ...extra }; };
    accounts.forEach((a) => { a.pool = null; });
    if (exits.length) {
      const own = { a1: badge('x1', now - 2 * day - 4000), a2: badge('x5', now - 6 * day - 50000), a3: badge('x2', now - 4 * day), a4: badge('x7', now - 3 * day) };
      Object.entries(own).forEach(([id, b]) => { const a = accounts.find((v) => v.id === id); a.pool = b; exits.find((e) => e.id === b.exit).taken_by = id; const v = { kind: exits.find((e) => e.id === b.exit).kind, label: exits.find((e) => e.id === b.exit).label, login: false }; a.net_now = v; });
    }
    if (/one\b/.test(scen)) accounts = [accounts[0]];
    if (/(^|-)empty$/.test(scen)) accounts = [];
    if (/longname/.test(scen)) accounts[0].name = 'Очень длинное название аккаунта для теста';
    // names people really type: emoji, guillemets, symbols
    if (/symbols/.test(scen)) ['🏠 Дом', '«Ромашка» опт', 'ООО «Вектор»', '#1 магазин', '📱'].forEach((n, i) => { accounts[i].name = n; });
    top.__HV = {
      scen,
      listeners: [],
      state: {
        accounts, active: accounts[0]?.id ?? null, panel_open: /settings/.test(scen),
        lock: { on: /lock/.test(scen), auto: /lock/.test(scen) ? 5 : 0 },
        groups: /group/.test(scen) ? { current: /pick/.test(scen) ? 'g1' : '', list: [
          { id: 'g1', name: 'Работа и магазин', color: '#7B61FF', accounts: ['a1', 'a3', 'a4'], notify: true, quiet: true, quiet_from: '19:00', quiet_to: '09:00' },
          { id: 'g2', name: 'Личное', color: '#F7891F', accounts: ['a2'], notify: false, quiet: false, quiet_from: '22:00', quiet_to: '08:00' },
        ] } : { current: '', list: [] },
        app_net: appNet, pool,
        update: /update/.test(scen) ? { version: '0.1.4', build: 42 } : null,
        version: '0.1.3', build: 17,
        settings: { sleep: !/nosleep/.test(scen), keep_recent: 2, sleep_after_min: 10, check_every_min: 15, files: 'picker', notifications: true, quiet: /quiet/.test(scen), quiet_from: '22:00', quiet_to: '08:00', zoom: 100, autostart: false, close_to_tray: false },
      },
      log: [],
      fail: /fail/.test(scen),
      emit(ev, payload) { for (const l of this.listeners) if (l.ev === ev) try { l.cb({ payload }); } catch (e) { console.error(e); } },
      push() { this.emit('state', structuredClone(this.state)); if (this.onchange) this.onchange(this.state); },
    };
  }
  const H = () => top.__HV;
  const cmds = {
    state_get: () => structuredClone(H().state),
    account_select: ({ id }) => { const s = H().state; s.active = id; s.panel_open = false; const a = s.accounts.find((x) => x.id === id); if (a) a.asleep = false; },
    panel_open: ({ intent } = {}) => {
      const s = H().state;
      if (intent && s.panel_open) setTimeout(() => H().emit('intent', { intent, solo: false }), 0);
      else if (intent) H().intent = 'solo:' + intent;
      s.panel_open = true;
    },
    backup_export: () => 'C:\\Users\\User\\Downloads\\Hivo Threads\\HivoThreads-копия-2026-12-18.json',
    panel_close: () => { H().state.panel_open = false; },
    account_update: ({ id, patch }) => { Object.assign(H().state.accounts.find((x) => x.id === id), patch); },
    net_set: ({ id, net }) => { const s = H().state; const v = !net ? null : net.kind === 'direct' ? { kind: 'direct', label: '', login: false } : net.kind === 'proxy' ? { kind: 'proxy', label: 'socks5://198.51.100.20:1080', login: true } : { kind: 'wg', label: '198.51.100.20:51820', login: false }; if (id == null) { s.app_net = v || { kind: 'direct', label: '', login: false }; s.accounts.forEach((a) => { if (!a.net) a.net_now = s.app_net; }); } else { const a = s.accounts.find((x) => x.id === id); a.net = v; a.net_now = v || s.app_net; } },
    pool_add: ({ files, list }) => { const s = H().state; const n = (files || []).length + (list ? list.split('\n').filter((l) => l.trim()).length : 0); for (let i = 0; i < n; i++) s.pool.exits.push({ id: 'n' + Math.random(), name: (files[i] || {}).name || 'socks5://198.51.100.' + i + ':1080', kind: files[i] ? 'wg' : 'proxy', label: '', country: 'de', seen: null, taken_by: null }); return { added: n, same: 0, errors: [] }; },
    pool_remove: ({ exit }) => { const s = H().state; s.pool.exits = exit ? s.pool.exits.filter((e) => e.id !== exit) : []; },
    pool_config: ({ everyDays, sameCountry }) => { const s = H().state; s.pool.every_days = everyDays; s.pool.same_country = sameCountry; },
    pool_account: ({ id, on }) => { const s = H().state; const a = s.accounts.find((x) => x.id === id); const free = s.pool.exits.find((e) => !e.taken_by); if (on && free) { free.taken_by = id; a.pool = { exit: free.id, name: free.name, country: free.country, seen: free.seen, since: Math.floor(Date.now() / 1000), next: Math.floor(Date.now() / 1000) + 7 * 86400, short: null, waiting: null }; } else a.pool = null; },
    pool_rotate: () => new Promise((ok) => setTimeout(() => ok(true), 500)),
    pool_check: () => null,
    net_check: () => new Promise((ok, no) => setTimeout(() => (/netfail/.test(H().scen) ? no('Прокси не принял логин или пароль') : ok(184)), 400)),
    net_status: () => ({ a1: { state: 'up', handshake_ago: 14, rx: 0, tx: 0 }, a2: { state: 'connecting', rx: 0, tx: 0 }, a4: { state: 'failed', error: 'Не нашёл сервер WireGuard «203.0.113.9:51820»', rx: 0, tx: 0 } }),
    account_move: ({ id, to }) => { const l = H().state.accounts; const i = l.findIndex((x) => x.id === id); const [a] = l.splice(i, 1); l.splice(to, 0, a); },
    account_remove: ({ id }) => { const s = H().state; s.accounts = s.accounts.filter((x) => x.id !== id); if (s.active === id) s.active = s.accounts[0]?.id ?? null; },
    account_add: ({ name } = {}) => { const s = H().state; const id = 'n' + s.accounts.length; s.accounts.push({ net: null, net_now: s.app_net, id, name: name || 'Аккаунт ' + (s.accounts.length + 1), color: '#00a7b5', unread: 0, asleep: false, checking: false, keep_awake: false, checked_at: 0 }); s.active = id; s.panel_open = false; },
    settings_set: ({ settings }) => { H().state.settings = settings; },
    lock_now: () => {},
    groups_set: ({ list }) => { H().state.groups.list = structuredClone(list); },
    groups_menu: () => {},
    lock_auto: ({ minutes }) => { H().state.lock.auto = minutes; },
    lock_set: ({ password, current }) => { const s = H().state; if (s.lock.on && current !== '1234') throw 'Неверный пароль'; if (password.length < 4) throw 'Не короче 4 символов'; s.lock = { on: true, auto: s.lock.auto }; },
    lock_off: ({ current }) => { if (current !== '1234') throw 'Неверный пароль'; H().state.lock = { on: false, auto: 0 }; },
    lock_open: ({ password }) => { if (password === '1234') return; H().tries = (H().tries || 0) + 1; throw H().tries >= 5 ? 'wait:30' : 'Неверный пароль'; },
    update_install: () => {},
  };
  window.__TAURI__ = {
    core: { invoke: async (cmd, args = {}, opts) => { H().log.push(cmd); const f = cmds[cmd]; const r = f ? f(args, opts) : null; if (cmd !== 'state_get') setTimeout(() => H().push(), 0); return r; } },
    event: { listen: async (ev, cb) => { H().listeners.push({ ev, cb }); return () => {}; }, emit: async (ev, p) => { H().emit(ev, p); } },
  };
})();
