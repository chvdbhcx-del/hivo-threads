// Settings → «Прокси и WireGuard»: how the whole app and each account go online (src/net.rs, src/wg.rs),
// and the form of a new account, where the network is chosen before the first sign-in.
// The page never gets a saved proxy password or WireGuard key back: only what net::View shows.
(() => {
  let snapN = null;
  let status = {};
  const open = new Map(); // what is being edited ('app', an account id, 'add') → its editor

  const KINDS = {
    inherit: 'Как в приложении',
    direct: 'Напрямую',
    proxy: 'Прокси',
    wg: 'WireGuard',
    pool: 'Из пула VPN',
  };
  const PROXY_HINT = 'SOCKS5 или HTTP, можно с логином: socks5://логин:пароль@1.2.3.4:1080 или 1.2.3.4:1080:логин:пароль';
  const WG_HINT = 'Вставьте текст файла .conf от вашего VPN или сервера WireGuard, или выберите сам файл.';
  const WG_PLACEHOLDER = '[Interface]\nPrivateKey = …\nAddress = 10.0.0.2/32\nDNS = 1.1.1.1\n\n[Peer]\nPublicKey = …\nEndpoint = 1.2.3.4:51820';
  // errors in what was typed (nothing to save) vs a server that does not answer now (may be saved anyway)
  const MALFORMED = /^(Не понял|Укажите|Прокси должен|HTTPS-прокси|В конфиге|PrivateKey|PublicKey|PresharedKey|Address|Endpoint)/;

  // a proxy host or a WireGuard endpoint comes from what was pasted: text, never markup
  const escN = (t) => String(t).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

  function ago(sec) {
    if (sec == null) return '';
    if (sec < 60) return `${sec} с назад`;
    if (sec < 3600) return `${Math.floor(sec / 60)} мин назад`;
    return `${Math.floor(sec / 3600)} ч назад`;
  }

  function describe(v) {
    if (!v || v.kind === 'direct') return 'напрямую';
    if (v.kind === 'proxy') return `прокси ${v.label}${v.login ? ' (с логином)' : ''}`;
    return `WireGuard ${v.label}`;
  }

  // the status line of the app or of an account: [text, dot class]
  function line(lane, view, a) {
    if (a && a.net_restart) return ['применится после перезапуска: закройте Hivo Threads и откройте снова', 'bad'];
    if (!view || view.kind === 'direct') return ['Напрямую, без прокси', 'off'];
    const base = describe(view);
    const what = base[0].toUpperCase() + base.slice(1);
    if (a && a.net_waiting) return [`${what} · включится, когда аккаунт откроется`, 'wait'];
    if (view.kind === 'proxy') return [what, 'ok'];
    const st = status[lane];
    if (!st || st.state === 'off') return [`${what} · ${a && a.asleep && !a.checking ? 'аккаунт спит, туннель поднимется при открытии' : 'запускается…'}`, 'wait'];
    if (st.state === 'failed') return [`${what} · ${st.error || 'туннель не запустился'}`, 'bad'];
    if (st.state === 'connecting') return [`${what} · сервер пока не ответил…`, 'wait'];
    return [`${what} · подключён${st.handshake_ago != null ? ', связь ' + ago(st.handshake_ago) : ''}`, 'ok'];
  }

  // ---------- the editor: kind + proxy field / WireGuard config, check before saving ----------

  // opts: { kinds: [...], kind, onSave(net|null) → Promise, onCancel, saveLabel }
  function editor(opts) {
    const el = document.createElement('div');
    el.className = 'net-edit';
    const name = 'k' + Math.random().toString(36).slice(2);
    el.innerHTML = `
      <div class="net-kinds" role="radiogroup" aria-label="Как выходить в интернет">
        ${opts.kinds.map((k) => `<label class="net-kind"><input type="radio" name="${name}" value="${k}"><span>${k === 'inherit' ? `${KINDS.inherit} <small>(${escN(describe(snapN && snapN.app_net))})</small>` : KINDS[k]}</span></label>`).join('')}
      </div>
      <div class="net-proxy" hidden>
        <input type="text" class="net-field" spellcheck="false" autocomplete="off" placeholder="socks5://логин:пароль@1.2.3.4:1080" aria-label="Адрес прокси">
      </div>
      <div class="net-wg" hidden>
        <textarea rows="8" spellcheck="false" autocomplete="off" placeholder="${WG_PLACEHOLDER}" aria-label="Конфиг WireGuard"></textarea>
      </div>
      <div class="net-hint" aria-live="polite"></div>
      <div class="net-line">
        <button class="btn ripple net-save"></button>
        <label class="btn ghost ripple net-file" hidden>${hvIcon('file')}Из файла .conf…<input type="file" accept=".conf,.txt,text/plain" hidden></label>
        <span class="net-sp"></span>
        ${opts.onCancel ? '<button class="btn ghost ripple net-cancel">Отмена</button>' : ''}
      </div>`;
    el.querySelectorAll('.ripple').forEach(hvRipple);
    const field = el.querySelector('.net-field');
    const area = el.querySelector('textarea');
    const hint = el.querySelector('.net-hint');
    const save = el.querySelector('.net-save');
    const file = el.querySelector('.net-file');
    const kind = () => (el.querySelector('input[type=radio]:checked') || {}).value;
    const setHint = (text, cls) => {
      hint.textContent = text;
      hint.classList.toggle('bad', cls === 'bad');
      hint.classList.toggle('good', cls === 'good');
      if (text) hvPlay(hint, cls === 'bad' ? 'shake' : cls === 'good' ? 'rise' : 'fade'); // refused: shake; checked: rises in
    };
    const reset = () => {
      delete save.dataset.force;
      field.removeAttribute('aria-invalid');
      area.removeAttribute('aria-invalid');
      const k = kind();
      save.textContent = k === 'proxy' || k === 'wg' ? 'Проверить и сохранить' : (opts.saveLabel || 'Сохранить');
      if (opts.saveLabel && (k === 'proxy' || k === 'wg')) save.textContent = 'Проверить и ' + opts.saveLabel[0].toLowerCase() + opts.saveLabel.slice(1);
      setHint(k === 'pool' ? 'Свой выход из «Пула VPN и прокси», ни с кем не общий; сам сменится по расписанию пула.' : k === 'proxy' ? PROXY_HINT : k === 'wg' ? WG_HINT : k === 'inherit' ? 'Аккаунт будет выходить в интернет так же, как всё приложение.' : 'Без прокси, с IP этого компьютера.');
    };
    const show = () => {
      const k = kind();
      el.querySelector('.net-proxy').hidden = k !== 'proxy';
      el.querySelector('.net-wg').hidden = k !== 'wg';
      file.hidden = k !== 'wg';
      reset();
    };
    el.querySelectorAll('input[type=radio]').forEach((r) => {
      r.checked = r.value === opts.kind;
      r.addEventListener('change', () => { show(); (kind() === 'proxy' ? field : kind() === 'wg' ? area : r).focus(); });
    });
    show();
    field.addEventListener('input', reset);
    area.addEventListener('input', reset);
    field.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); save.click(); } });
    file.querySelector('input').addEventListener('change', async (e) => {
      const f = e.target.files && e.target.files[0];
      e.target.value = '';
      if (!f) return;
      if (f.size > 64 * 1024) return setHint('Это не похоже на конфиг WireGuard: файл слишком большой.', 'bad');
      area.value = await f.text();
      reset();
      announce(`Файл ${f.name} загружен`);
    });
    if (opts.onCancel) {
      el.querySelector('.net-cancel').addEventListener('click', opts.onCancel);
      el.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.stopPropagation(); opts.onCancel(); } });
    }

    save.addEventListener('click', async () => {
      const k = kind();
      let net = null;
      if (k === 'direct') net = { kind: 'direct' };
      else if (k === 'pool') net = { kind: 'pool' };
      else if (k === 'proxy') {
        if (!field.value.trim()) { field.focus(); return setHint('Укажите адрес прокси.', 'bad'); }
        net = { kind: 'proxy', url: field.value.trim() };
      } else if (k === 'wg') {
        if (!area.value.trim()) { area.focus(); return setHint('Вставьте конфиг WireGuard.', 'bad'); }
        net = { kind: 'wg', conf: area.value.trim() };
      }
      const input = k === 'proxy' ? field : area;
      const label = save.dataset.label || (save.dataset.label = save.textContent);
      if (net && net.kind !== 'direct' && net.kind !== 'pool' && !save.dataset.force) {
        save.disabled = true;
        save.setAttribute('aria-busy', 'true');
        save.textContent = k === 'wg' ? 'Проверяю туннель…' : 'Проверяю прокси…';
        setHint(k === 'wg' ? 'Подключаюсь к серверу WireGuard и открываю через него www.threads.com…' : 'Открываю www.threads.com через прокси…');
        try {
          const ms = await invoke('net_check', { net });
          setHint(`${k === 'wg' ? 'Туннель' : 'Прокси'} работает: www.threads.com открылся за ${ms} мс.`, 'good');
        } catch (err) {
          const msg = String(err);
          save.disabled = false;
          save.removeAttribute('aria-busy');
          input.setAttribute('aria-invalid', 'true');
          if (MALFORMED.test(msg)) save.textContent = label;
          else { save.textContent = 'Сохранить всё равно'; save.dataset.force = '1'; }
          setHint(msg, 'bad');
          return;
        }
        save.removeAttribute('aria-busy');
      }
      save.disabled = true;
      try {
        await opts.onSave(net);
      } catch (err) {
        setHint(String(err), 'bad');
      } finally {
        save.disabled = false;
        save.textContent = label; // «Проверяю…» is over, saved or not
        delete save.dataset.force;
      }
    });
    return { el, focus: () => (el.querySelector('input[type=radio]:checked') || el.querySelector('input')).focus() };
  }

  // ---------- rows: the app, then each account ----------

  function row(lane) {
    const el = document.createElement('div');
    el.className = 'net-acc';
    el.dataset.lane = lane;
    el.innerHTML = `
      <div class="net-top">
        <span class="av" aria-hidden="true"></span>
        <span class="net-mid"><b class="nm"></b><small class="net-st" role="status"><i class="dot"></i><span></span></small></span>
        <button class="btn ghost ripple net-change">Изменить</button>
      </div>
      <div class="net-slot"></div>`;
    el.querySelectorAll('.ripple').forEach(hvRipple);
    el.querySelector('.net-change').addEventListener('click', () => toggle(lane));
    return el;
  }

  function close(lane) {
    const ed = open.get(lane);
    if (!ed) return;
    open.delete(lane);
    const host = document.querySelector(`.net-acc[data-lane="${lane}"]`);
    if (host) host.classList.remove('open');
    hvLeave(ed.el, 'leaving', 160).then(() => ed.el.remove());
    if (host) host.querySelector('.net-change').focus();
    paint();
  }

  function toggle(lane) {
    if (open.has(lane)) return close(lane);
    const host = document.querySelector(`.net-acc[data-lane="${lane}"]`);
    const app = lane === 'app';
    const a = !app && snapN.accounts.find((x) => x.id === lane);
    const cur = app ? snapN.app_net : a.net;
    const kind = app ? cur.kind : cur ? cur.kind : 'inherit';
    const ed = editor({
      kinds: app ? ['direct', 'proxy', 'wg'] : ['inherit', 'direct', 'proxy', 'wg'],
      kind,
      onCancel: () => close(lane),
      onSave: async (net) => {
        await invoke('net_set', { id: app ? null : lane, net });
        close(lane);
        const who = app ? 'Всё приложение' : hvQ(a.name);
        const how = !net ? 'как в приложении' : net.kind === 'direct' ? 'напрямую' : net.kind === 'proxy' ? 'через прокси' : 'через WireGuard';
        toast(`${who}: ${how}. Страницы откроются заново.`);
      },
    });
    open.set(lane, ed);
    host.classList.add('open');
    host.querySelector('.net-slot').append(ed.el);
    ed.focus();
    paint();
  }

  function paint() {
    if (!snapN) return;
    // the app
    const appBox = $('#netApp');
    let appRow = appBox.firstElementChild;
    if (!appRow) { appRow = row('app'); appBox.append(appRow); }
    appRow.querySelector('.av').innerHTML = hvIcon('tunnel');
    appRow.querySelector('.av').classList.add('app');
    appRow.querySelector('.nm').textContent = 'Всё приложение';
    paintRow(appRow, line('app', snapN.app_net, null), 'Изменить сеть всего приложения');
    // accounts
    const list = $('#netList');
    const have = new Map([...list.children].map((el) => [el.dataset.lane, el]));
    let prev = null;
    for (const a of snapN.accounts) {
      let el = have.get(a.id);
      if (!el) el = row(a.id);
      have.delete(a.id);
      if (prev ? prev.nextSibling !== el : list.firstChild !== el) (prev ? prev.after(el) : list.prepend(el));
      prev = el;
      const av = el.querySelector('.av');
      av.style.setProperty('--c', a.color);
      av.textContent = hvInitials(a.name);
      el.querySelector('.nm').textContent = a.name;
      const [text, cls] = line(a.id, a.net_now, a);
      const pooled = a.pool && a.pool.exit;
      paintRow(el, [pooled ? `Из пула · ${text[0].toLowerCase()}${text.slice(1)}` : a.net ? text : `Как в приложении · ${text[0].toLowerCase()}${text.slice(1)}`, cls], `Изменить сеть ${hvQ(a.name)}`);
    }
    have.forEach((el) => { open.delete(el.dataset.lane); el.remove(); });
    $('#netNone').hidden = snapN.accounts.length > 0;
  }

  function paintRow(el, [text, cls], label) {
    const st = el.querySelector('.net-st');
    st.querySelector('span').textContent = text;
    st.className = `net-st ${cls}`;
    const b = el.querySelector('.net-change');
    b.textContent = open.has(el.dataset.lane) ? 'Свернуть' : 'Изменить';
    b.setAttribute('aria-expanded', String(open.has(el.dataset.lane)));
    b.setAttribute('aria-label', label);
  }

  async function poll() {
    if (!snapN || document.hidden) return;
    const any = snapN.app_net.kind === 'wg' || snapN.accounts.some((a) => a.net_now.kind === 'wg');
    if (!any) return;
    // an account that follows the app shows the app's tunnel
    try {
      status = await invoke('net_status');
      for (const a of snapN.accounts) if (!a.net && !status[a.id] && status.app) status[a.id] = status.app;
      paint();
    } catch (_) { /* the panel is closing */ }
  }

  // ---------- «Добавить аккаунт»: name and network before the first sign-in ----------

  let addEd = null;
  function openAdd() {
    const box = $('#addForm');
    if (addEd) { box.querySelector('input.add-name').focus(); return; }
    box.hidden = false;
    box.innerHTML = `
      <div class="add-head"><b>Новый аккаунт</b><small>Сначала выберите, как он выходит в интернет: Threads увидит этот IP уже на входе.</small></div>
      <input class="add-name" type="text" maxlength="40" spellcheck="false" aria-label="Название аккаунта" placeholder="Название, например «Работа»">`;
    addEd = editor({
      kinds: ['inherit', 'direct', 'proxy', 'wg'].concat(snapN && snapN.pool && snapN.pool.exits.length ? ['pool'] : []),
      kind: snapN && snapN.pool && snapN.pool.exits.length ? 'pool' : 'inherit',
      saveLabel: 'Открыть вход в Threads',
      onCancel: closeAdd,
      onSave: async (net) => {
        const name = box.querySelector('.add-name').value.trim() || null;
        const pool = !!net && net.kind === 'pool';
        await invoke('account_add', { net: pool ? null : net, name, pool });
        closeAdd(true);
      },
    });
    box.append(addEd.el);
    $('#add').hidden = true;
    box.querySelector('.add-name').focus();
    box.scrollIntoView({ block: 'nearest', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
  }
  function closeAdd(done) {
    const box = $('#addForm');
    addEd = null;
    hvLeave(box, 'leaving', 160).then(() => { if (!addEd) { box.hidden = true; box.classList.remove('leaving'); box.innerHTML = ''; } });
    $('#add').hidden = false;
    if (!done) $('#add').focus();
  }
  window.hvOpenAdd = openAdd;
  if (window.hvAddPending) { window.hvAddPending = false; setTimeout(openAdd, 0); }
  $('#add').addEventListener('click', openAdd);

  function take(s) { snapN = s; paint(); poll(); }
  listen('state', (e) => take(e.payload));
  invoke('state_get').then(take).catch(() => {});
  setInterval(poll, 2000);
})();
