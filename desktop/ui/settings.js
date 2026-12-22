// Settings panel: shared settings for all accounts and the account list. Local page with IPC,
// shown in place of the Threads page while open.
const { invoke } = window.__TAURI__.core;
const { listen, emit } = window.__TAURI__.event;

let snap = null;
let focusId = (location.hash.match(/account=([0-9a-f]+)/) || [])[1] || null;
const page = document.getElementById('page');
const $ = (s) => document.querySelector(s);

document.querySelectorAll('[data-icon]').forEach((el) => {
  // data-fam: the Hivo family shape (family-icons.js) of each section
  const svg = el.dataset.fam && window.hvFamilyIcon ? hvFamilyIcon(el.dataset.fam) : hvIcon(el.dataset.icon);
  if (el.tagName === 'H2') el.insertAdjacentHTML('afterbegin', svg); else el.innerHTML = svg;
});
$('#close').innerHTML = hvIcon('close');
document.querySelectorAll('.ripple').forEach(hvRipple);
hvAutoMotion(); // data-m elements in settings.html animate when they are shown (icons.js, motion.css)

function enter() {
  page.classList.remove('enter');
  void page.offsetWidth;
  page.classList.add('enter');
  hvPlay(document.querySelector('.hv-nav'), 'side'); // the sections list comes in next to the rail
  // give the scroller focus so PageDown/Space/End/arrows scroll at once (focus-account focuses the name field instead)
  if (!focusId) page.focus({ preventScroll: true });
}

// announce through a live region that stays in the tree; clearing first repeats identical messages
function announce(text) {
  const sr = $('#sr');
  sr.textContent = '';
  requestAnimationFrame(() => { sr.textContent = text; });
}

function toast(text, { error = false } = {}) {
  const t = $('#toast');
  t.textContent = text;
  t.classList.toggle('err', error);
  t.hidden = false;
  // a refused value: the field being edited shakes (motion.css «shake»)
  const f = document.activeElement;
  if (error && f && f.matches('input:not([type=checkbox]):not([type=radio]), textarea, select')) hvShake(f);
  announce(text);
  t.style.animation = 'none'; void t.offsetWidth; t.style.animation = '';
  clearTimeout(toast.t);
  t.classList.remove('leaving');
  const hide = () => hvLeave(t).then(() => { if (t.classList.contains('leaving')) { t.hidden = true; t.classList.remove('leaving'); } });
  toast.t = setTimeout(hide, error ? 10000 : 4000);
  // hovering keeps it up for reading; leaving gives a few more seconds
  t.onmouseenter = () => { clearTimeout(toast.t); t.classList.remove('leaving'); };
  t.onmouseleave = () => { clearTimeout(toast.t); toast.t = setTimeout(hide, 3000); };
}

// Closing the panel: it fades out first, then the Threads page slides in.
let closingPanel = false;
async function closePanel() {
  if (closingPanel) return;
  closingPanel = true;
  await hvLeave(document.body, 'leaving', 170); // the page and header fade (settings.css)
  try { await invoke('panel_close'); } finally {
    document.body.classList.remove('leaving');
    closingPanel = false;
  }
}

async function askRemove(id) {
  const cur = snap.accounts.find((x) => x.id === id);
  if (!cur) return false;
  const yes = await hvDialog({
    title: `Удалить ${hvQ(cur.name)}?`,
    text: 'Вход в Threads на этом компьютере для него будет удалён (куки и данные профиля). Сам аккаунт Threads не удаляется.',
    ok: 'Удалить', danger: true,
  });
  if (yes) await invoke('account_remove', { id });
  return yes;
}

function fmtTime(sec) {
  return sec ? new Date(sec * 1000).toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' }) : '';
}

function status(a) {
  const wg = a.net_now && a.net_now.kind === 'wg' ? ' · WireGuard' : a.net_now && a.net_now.kind === 'proxy' ? ' · прокси' : '';
  if (a.id === snap.active) return '<span class="dot"></span>Открыт сейчас' + wg;
  if (a.checking) return '<span class="dot check"></span>Проверяется…' + wg;
  if (a.asleep) return `<span class="dot sleep"></span>Спит${a.checked_at ? ' · проверено в ' + fmtTime(a.checked_at) : ''}${wg}`;
  return '<span class="dot"></span>Загружен' + wg;
}

function accountRow(a) {
  const row = document.createElement('div');
  row.className = 'acc';
  row.dataset.id = a.id;
  row.innerHTML = `
    <label class="av" title="Цвет"><span class="ini"></span><input type="color"></label>
    <div class="mid"><input class="name" aria-label="Имя аккаунта" maxlength="40" spellcheck="false"><span class="st" id="st-${a.id}"></span></div>
    <span class="unread" id="un-${a.id}" role="img" hidden></span>
    <div class="tools" role="toolbar">
      <button class="keep" title="Не усыплять">${hvIcon('bolt')}</button>
      <button class="rl" title="Перезагрузить">${hvIcon('reload')}</button>
      <button class="mv up" title="Выше">${hvIcon('up')}</button>
      <button class="mv dn" title="Ниже">${hvIcon('down')}</button>
      <button class="danger rm" title="Удалить аккаунт">${hvIcon('trash')}</button>
    </div>`;
  const id = a.id;
  const name = row.querySelector('.name');
  const save = () => invoke('account_update', { id, patch: { name: name.value } });
  name.addEventListener('change', save);
  name.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter') return;
    // keep focus in the field: blurring would drop it to <body> and lose the screen reader's place
    e.preventDefault();
    const cur = snap.accounts.find((x) => x.id === id);
    if (name.value.trim() && cur && name.value !== cur.name) { save(); announce('Имя сохранено'); }
    name.select();
  });
  row.querySelector('input[type=color]').addEventListener('change', (e) => invoke('account_update', { id, patch: { color: e.target.value } }));
  row.querySelector('.keep').addEventListener('click', () => {
    const cur = snap.accounts.find((x) => x.id === id);
    if (!cur) return; // the account was just removed: its row is leaving
    invoke('account_update', { id, patch: { keep_awake: !cur.keep_awake } });
  });
  row.querySelector('.rl').addEventListener('click', () => {
    const cur = snap.accounts.find((x) => x.id === id);
    // a sleeping account has no loaded page: the backend skips the reload
    if (cur && cur.asleep && !cur.checking) return toast(`${hvQ(cur.name)} спит — страница загрузится при открытии`);
    invoke('account_reload', { id });
    toast('Страница перезагружается');
  });
  // Alt+↑/↓ anywhere in the row: same keys as on rail tiles (and the only keyboard path when 'Выше'/'Ниже' are hidden)
  row.addEventListener('keydown', (e) => {
    if (e.altKey && (e.key === 'ArrowUp' || e.key === 'ArrowDown')) { e.preventDefault(); move(id, e.key === 'ArrowUp' ? -1 : 1); }
  });
  row.querySelector('.up').addEventListener('click', () => move(id, -1));
  row.querySelector('.dn').addEventListener('click', () => move(id, 1));
  row.querySelector('.rm').addEventListener('click', () => askRemove(id));
  row.querySelector('.av').addEventListener('click', (e) => { if (e.target.tagName !== 'INPUT') row.querySelector('input[type=color]').click(); });
  // roving tabindex: the row's tools are one Tab stop, ←/→/Home/End move inside it (as on the rail)
  const tools = row.querySelector('.tools');
  tools.addEventListener('focusin', (e) => { if (e.target.closest('button')) syncTools(row, e.target.closest('button')); });
  tools.addEventListener('keydown', (e) => {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const bs = toolButtons(row);
    const i = bs.indexOf(document.activeElement);
    if (i < 0 || !bs.length) return;
    const j = { ArrowLeft: i - 1, ArrowRight: i + 1, Home: 0, End: bs.length - 1 }[e.key];
    if (j === undefined) return;
    e.preventDefault();
    bs[(j + bs.length) % bs.length].focus();
  });
  return row;
}

// visible, enabled tool buttons of a row (the 'Выше'/'Ниже' pair is hidden by CSS in a narrow pane)
function toolButtons(row) {
  return [...row.querySelectorAll('.tools button')].filter((b) => !b.hidden && !b.disabled && b.getClientRects().length);
}
function syncTools(row, cur) {
  const bs = toolButtons(row);
  if (!bs.includes(cur)) cur = bs.find((b) => b.tabIndex === 0) || bs[0];
  row.querySelectorAll('.tools button').forEach((b) => { b.tabIndex = b === cur ? 0 : -1; });
}
matchMedia('(max-width: 560px)').addEventListener('change', () => document.querySelectorAll('.acc').forEach((r) => syncTools(r)));

function move(id, d) {
  const i = snap.accounts.findIndex((x) => x.id === id);
  const to = i + d;
  if (to < 0 || to >= snap.accounts.length) return;
  const a = snap.accounts[i];
  const n = snap.accounts.length;
  invoke('account_move', { id, to }).then(() => announce(`${hvQ(a.name)}: ${to + 1}-е место из ${n}`), () => {});
}

// the welcome screen while there are no accounts; «Добавить первый аккаунт» leads to the usual add form
let welcomeGone = false;
function renderWelcome() {
  const on = !snap.accounts.length && !welcomeGone;
  document.body.classList.toggle('hv-welcome', on);
}
$('#wAdd').addEventListener('click', () => {
  welcomeGone = true; renderWelcome();
  if (window.hvOpenAdd) window.hvOpenAdd(); else window.hvAddPending = true;
});
$('#wRestore').addEventListener('click', () => $('#bkFile').click());

function renderAccounts() {
  if (snap.accounts.length) welcomeGone = false;
  renderWelcome();
  // with no accounts this panel is the empty screen: closing it would leave a blank pane
  $('#close').hidden = !snap.accounts.length;
  const box = $('#accounts');
  const current = () => [...box.children].filter((el) => !el.classList.contains('leaving'));
  const slide = hvFlip(current); // reordered rows glide to their new places
  const have = new Map(current().map((el) => [el.dataset.id, el]));
  const f = document.activeElement;
  const rows = current();
  const fi = rows.findIndex((el) => el.contains(f));
  let prev = null;
  const last = snap.accounts.length - 1;
  snap.accounts.forEach((a, i) => {
    let row = have.get(a.id);
    if (!row) row = accountRow(a);
    have.delete(a.id);
    if (prev ? prev.nextSibling !== row : box.firstChild !== row) (prev ? prev.after(row) : box.prepend(row));
    prev = row;
    row.querySelector('.av').style.setProperty('--c', a.color);
    const ini = hvInitials(a.name);
    row.querySelector('.ini').textContent = ini;
    row.querySelector('.av').dataset.len = [...ini].length;
    row.querySelector('input[type=color]').value = a.color;
    const name = row.querySelector('.name');
    if (document.activeElement !== name) name.value = a.name;
    row.querySelector('.st').innerHTML = status(a);
    const u = row.querySelector('.unread');
    if (a.unread && u.textContent && u.textContent !== String(a.unread > 99 ? '99+' : a.unread)) hvPlay(u, 'badge'); // the count changed
    u.hidden = !a.unread;
    u.textContent = a.unread > 99 ? '99+' : a.unread;
    u.setAttribute('aria-label', `Непрочитанных: ${a.unread}`);
    // status line and unread count are not focusable: read them with the name field; a zero count is left out, like the badge
    name.setAttribute('aria-describedby', a.unread ? `st-${a.id} un-${a.id}` : `st-${a.id}`);
    row.classList.toggle('asleep', a.asleep && !a.checking);
    const keep = row.querySelector('.keep');
    keep.classList.toggle('on', a.keep_awake);
    // sleep mode off: the per-account switch means nothing, hide it (as the rail hides its bolt mark)
    keep.hidden = !snap.settings.sleep;
    keep.title = a.keep_awake ? 'Не усыплять: включено' : 'Не усыплять';
    keep.setAttribute('aria-pressed', String(a.keep_awake));
    keep.setAttribute('aria-label', `Не усыплять ${hvQ(a.name)}`);
    row.querySelector('input[type=color]').setAttribute('aria-label', `Цвет ${hvQ(a.name)}`);
    row.querySelector('.av').title = 'Изменить цвет';
    const rl = row.querySelector('.rl');
    const sleeping = a.asleep && !a.checking;
    rl.setAttribute('aria-label', `Перезагрузить ${hvQ(a.name)}`);
    rl.setAttribute('aria-disabled', String(sleeping));
    rl.title = sleeping ? 'Аккаунт спит — загрузится при открытии' : 'Перезагрузить';
    row.querySelector('.up').setAttribute('aria-label', `Переместить ${hvQ(a.name)} выше`);
    row.querySelector('.dn').setAttribute('aria-label', `Переместить ${hvQ(a.name)} ниже`);
    row.querySelector('.rm').setAttribute('aria-label', `Удалить ${hvQ(a.name)}`);
    const up = row.querySelector('.up'), dn = row.querySelector('.dn');
    up.disabled = i === 0;
    dn.disabled = i === last;
    row.querySelectorAll('.mv').forEach((b) => { b.hidden = snap.accounts.length < 2; });
    // keep keyboard focus inside the row when its arrow button becomes disabled
    if (f === dn && dn.disabled && !up.disabled) up.focus();
    if (f === up && up.disabled && !dn.disabled) dn.focus();
    row.querySelector('.tools').setAttribute('aria-label', `Действия: ${hvQ(a.name)}`);
    syncTools(row, row.contains(document.activeElement) ? document.activeElement : null);
  });
  // moving a row in the DOM drops focus inside it (Alt+↑/↓ in the name field): give it back
  if (f && f !== document.body && f.isConnected && document.activeElement === document.body && !f.disabled) f.focus();
  if (fi >= 0 && have.has(rows[fi].dataset.id)) {
    const left = current().filter((el) => !have.has(el.dataset.id));
    const next = left[fi] || left[fi - 1];
    (next ? next.querySelector('.rm') : $('#add')).focus();
  }
  slide();
  // a removed account's row folds away, then the rows below move up
  have.forEach((el) => {
    el.setAttribute('aria-hidden', 'true');
    el.inert = true;
    hvLeave(el, 'leaving', 260).then(() => { const up = hvFlip(current); el.remove(); up(); });
  });
  $('#noAcc').hidden = snap.accounts.length > 0;
  $('#orderHint').hidden = snap.accounts.length < 2;
}

function renderSettings() {
  const s = snap.settings;
  document.querySelectorAll('[data-k]').forEach((el) => {
    const v = s[el.dataset.k];
    if (el.type === 'checkbox') el.checked = !!v;
    // a time being typed is not taken away by a refresh
    else if (el.type !== 'text' || document.activeElement !== el) el.value = String(v);
  });
  document.querySelectorAll('input[name=files]').forEach((r) => { r.checked = r.value === s.files; });
  document.querySelectorAll('.dep').forEach((d) => { d.classList.toggle('off', !s[d.dataset.dep]); d.inert = !s[d.dataset.dep]; });
  $('#ver').textContent = `Hivo Threads ${snap.version} · сборка\u00a0${snap.build}`;
  $('#install').hidden = !snap.update;
  // the newest version is already known: checking again only competes with 'Установить'
  const chk = $('#check');
  if (snap.update && document.activeElement === chk) { chk.hidden = true; $('#install').focus(); }
  chk.hidden = !!snap.update;
  if (snap.update) {
    $('#updState').textContent = `Доступна версия ${snap.update.version} · сборка\u00a0${snap.update.build}`;
    if (!installBusy) $('#install').setAttribute('aria-label', `Установить обновление ${snap.update.version}`);
  }
}

function applyFocus() {
  if (!focusId) return;
  const row = document.querySelector(`.acc[data-id="${focusId}"]`);
  focusId = null;
  if (!row) return;
  row.scrollIntoView({ block: 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  row.classList.add('focus');
  const name = row.querySelector('.name');
  name.focus(); name.select();
  setTimeout(() => row.classList.remove('focus'), 1800);
}

function render() { renderAccounts(); renderSettings(); applyFocus(); }

function save(patch) {
  const settings = { ...snap.settings, ...patch };
  snap.settings = settings;
  renderSettings();
  invoke('settings_set', { settings });
}

document.querySelectorAll('[data-k]').forEach((el) => el.addEventListener('change', () => {
  save({ [el.dataset.k]: el.type === 'checkbox' ? el.checked : 'num' in el.dataset ? Number(el.value) : el.value });
}));
document.querySelectorAll('input[name=files]').forEach((r) => r.addEventListener('change', async () => {
  // Changing the files mode reloads every Threads page (rebuild_webviews), so ask first;
  // this also keeps arrow keys in the radio group from rebuilding pages on each step.
  const v = r.value;
  document.querySelectorAll('input[name=files]').forEach((x) => { x.checked = x.value === snap.settings.files; });
  const yes = await hvDialog({
    title: 'Сменить режим файлов?',
    text: 'Все страницы Threads перезагрузятся, недописанные посты могут пропасть.',
    ok: 'Сменить',
  });
  if (!yes) { r.focus(); return; }
  document.querySelectorAll('input[name=files]').forEach((x) => { x.checked = x.value === v; });
  save({ files: v });
  toast('Страницы Threads перезапускаются с новым режимом файлов');
}));
$('#close').addEventListener('click', closePanel);
document.addEventListener('keydown', (e) => {
  if (e.key !== 'Escape' || e.defaultPrevented) return;
  if (!snap.accounts.length || document.querySelector('dialog[open]')) return;
  if (e.target.matches?.('.acc .name')) {
    // Esc in the rename field cancels the edit instead of closing the panel
    const a = snap.accounts.find((x) => x.id === e.target.closest('.acc').dataset.id);
    // first Esc reverts an edit and keeps focus here; Esc on an unchanged name closes the panel
    if (a && e.target.value !== a.name) {
      e.target.value = a.name;
      e.target.select();
      return;
    }
  }
  closePanel();
});
// «Добавить аккаунт» opens the new-account form (net.js): name and network before the sign-in
$('#checkNow').addEventListener('click', () => {
  const n = snap.accounts.filter((a) => a.asleep && !a.checking).length;
  if (!n) return toast('Сейчас нет спящих аккаунтов');
  invoke('check_sleeping_now');
  toast(n === 1 ? 'Проверяем 1 спящий аккаунт' : `Проверяем спящие аккаунты: ${n}`);
});
$('#downloads').addEventListener('click', () => invoke('downloads_open'));
let checkTimer = 0;
function checkDone() {
  if (!checkTimer) return;
  clearTimeout(checkTimer);
  checkTimer = 0;
  $('#check').textContent = 'Проверить';
  $('#check').setAttribute('aria-label', 'Проверить обновления');
  $('#check').removeAttribute('aria-busy');
  setBusyLock($('#check'), false);
}
// Busy buttons use aria-disabled, not disabled: a disabled button drops keyboard focus,
// and then the 'Проверяем…' label is never read and focus does not come back.
function setBusyLock(btn, on) {
  if (on) btn.setAttribute('aria-disabled', 'true'); else btn.removeAttribute('aria-disabled');
}
$('#check').addEventListener('click', () => {
  if (checkTimer) return;
  setBusyLock($('#check'), true);
  $('#check').setAttribute('aria-busy', 'true');
  $('#check').textContent = 'Проверяем…';
  $('#check').setAttribute('aria-label', 'Проверяем обновления…');
  announce('Проверяем обновления…');
  checkTimer = setTimeout(checkDone, 20000);
  invoke('update_check').catch((e) => { checkDone(); toast(String(e), { error: true }); });
});
// Shared with the rail's update tile through the 'install-busy' event.
let installBusy = false;
function setInstallBusy(on) {
  installBusy = !!on;
  const btn = $('#install');
  setBusyLock(btn, installBusy);
  btn.textContent = installBusy ? 'Загрузка…' : 'Установить';
  btn.setAttribute('aria-label', installBusy ? 'Загрузка обновления…' : snap?.update ? `Установить обновление ${snap.update.version}` : 'Установить обновление');
  if (installBusy) btn.setAttribute('aria-busy', 'true'); else btn.removeAttribute('aria-busy');
  setBusyLock($('#check'), installBusy || !!checkTimer);
}
$('#install').addEventListener('click', () => installNow());
async function installNow() {
  if (!snap.update || installBusy || !(await hvAskInstall(snap.update))) return false;
  setInstallBusy(true);
  emit('install-busy', true);
  toast('Скачиваем и проверяем обновление…');
  try { await invoke('update_install'); } catch (e) { toast('Обновление не установлено: ' + e, { error: true }); } finally {
    setInstallBusy(false);
    emit('install-busy', false);
  }
  return true;
}

// Name each switch/radio by its <b> only; the <small> text becomes its description.
document.querySelectorAll('label.row').forEach((l, i) => {
  const inp = l.querySelector('input'); const b = l.querySelector('b'); const sm = l.querySelector('small');
  if (!inp || !b) return;
  b.id ||= 'lbl' + i;
  inp.setAttribute('aria-labelledby', b.id);
  if (sm) { sm.id ||= 'dsc' + i; inp.setAttribute('aria-describedby', sm.id); }
});
// the app's files are not being saved (no room on the disk, a damaged file): said at once and when it changes
let saveTold = '';
const saveProblem = () => { const t = snap.save_problem || ''; if (t && t !== saveTold) toast(t, { error: true }); saveTold = t; };
listen('state', (e) => { snap = e.payload; render(); saveProblem(); });
listen('install-busy', (e) => setInstallBusy(e.payload));
listen('notice', (e) => { checkDone(); toast(String(e.payload)); });
listen('opened', () => enter());
// The rail asks for things its narrow strip cannot show: a dialog or a message, here in the panel.
// `solo`: the panel was opened only for this and closes again afterwards.
async function runIntent(intent, solo) {
  await ready;
  let stay = false;
  if (intent === 'groups') { // the rail's menu: «Настроить группы…»
    const c = $('#groupsCard');
    c.scrollIntoView({ block: 'start', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
    if (window.hvFlash) hvFlash(c);
    return;
  }
  if (intent.startsWith('remove:')) await askRemove(intent.slice(7));
  else if (intent === 'install') stay = await installNow();
  else if (intent === 'switch') { await window.hvSwitcher(solo); return; }
  else if (intent === 'add') { stay = true; if (window.hvOpenAdd) window.hvOpenAdd(); else window.hvAddPending = true; }
  else if (intent.startsWith('notice:') || intent.startsWith('error:')) {
    const err = intent.startsWith('error:');
    await hvDialog({ title: err ? 'Не получилось' : 'Hivo Threads', text: intent.slice(intent.indexOf(':') + 1), ok: 'Понятно', cancel: null });
  }
  if (solo && !stay && snap.accounts.length) closePanel();
}
listen('intent', (e) => runIntent(e.payload.intent, e.payload.solo));
listen('focus-account', (e) => { focusId = e.payload; enter(); applyFocus(); });

let ready = invoke('state_get').then((s) => { snap = s; render(); enter(); saveProblem(); });
{
  const m = location.hash.match(/intent=([^&]+)/);
  if (m) {
    const raw = decodeURIComponent(m[1]);
    const solo = raw.startsWith('solo:');
    runIntent(solo ? raw.slice(5) : raw, solo);
  }
}
