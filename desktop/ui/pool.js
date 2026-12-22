// Settings → «Пул VPN и прокси» (src/pool.rs): exits (WireGuard configs, proxies), which account has which,
// how often they change. The page never gets a key or a proxy password back, only what pool::View shows.
(() => {
  let snapP = null;
  const busy = new Set(); // account ids with a change or check in progress

  const NAMES = { de: 'Германия', nl: 'Нидерланды', pl: 'Польша', fr: 'Франция', gb: 'Великобритания', us: 'США', fi: 'Финляндия', se: 'Швеция',
    ee: 'Эстония', lv: 'Латвия', lt: 'Литва', cz: 'Чехия', at: 'Австрия', ch: 'Швейцария', it: 'Италия', es: 'Испания', tr: 'Турция', kz: 'Казахстан',
    ru: 'Россия', ua: 'Украина', by: 'Беларусь', ge: 'Грузия', am: 'Армения', ro: 'Румыния', bg: 'Болгария', md: 'Молдова', rs: 'Сербия', ae: 'ОАЭ' };
  const cc = (c) => (c && c !== '?' ? c.toUpperCase() : '?');
  const ccTitle = (c) => NAMES[c] || (c && c !== '?' ? c.toUpperCase() : 'страна неизвестна');

  function date(sec) {
    if (!sec) return '';
    const d = new Date(sec * 1000);
    const now = new Date();
    const days = Math.round((new Date(d).setHours(0, 0, 0, 0) - new Date(now).setHours(0, 0, 0, 0)) / 864e5);
    const hm = d.toLocaleTimeString('ru-RU', { hour: '2-digit', minute: '2-digit' });
    if (days === 0) return `сегодня в ${hm}`;
    if (days === 1) return `завтра в ${hm}`;
    if (days === -1) return `вчера в ${hm}`;
    return d.toLocaleDateString('ru-RU', { day: 'numeric', month: 'long' });
  }

  function msg(text, cls) {
    const el = $('#poolMsg');
    el.textContent = text || '';
    el.classList.toggle('bad', cls === 'bad');
    el.classList.toggle('good', cls === 'good');
    if (text) hvPlay(el, cls === 'bad' ? 'shake' : cls === 'good' ? 'rise' : 'fade'); // refused: shake; done: rises in
  }

  const SHORT = {
    none_free: 'все выходы заняты другими аккаунтами: добавьте ещё',
    none_in_country: 'в этой стране нет свободного выхода: остаётся на прежнем',
  };

  // ---------- summary ----------

  function paintSum(p) {
    const box = $('#poolSum');
    if (!p.exits.length) {
      box.innerHTML = '<span>Пул пуст. Добавьте конфиги WireGuard или список прокси — файлами или текстом.</span>';
      return;
    }
    const taken = p.exits.filter((e) => e.taken_by).length;
    const kinds = { wg: 0, proxy: 0 };
    p.exits.forEach((e) => { kinds[e.kind] = (kinds[e.kind] || 0) + 1; });
    const parts = [kinds.wg ? `${kinds.wg} WireGuard` : '', kinds.proxy ? `${kinds.proxy} прокси` : ''].filter(Boolean).join(', ');
    box.innerHTML = `<b>${p.exits.length} ${plural(p.exits.length, 'выход', 'выхода', 'выходов')}</b><span>${parts} · занято ${taken}</span>`;
    for (const [c, n] of p.countries) {
      const s = document.createElement('span');
      s.className = 'cc' + (c === '?' ? ' unk' : '');
      s.title = ccTitle(c);
      s.innerHTML = `${cc(c)} <small>${n}</small>`;
      box.append(s);
    }
  }

  function plural(n, one, few, many) {
    const a = n % 10, b = n % 100;
    if (a === 1 && b !== 11) return one;
    if (a >= 2 && a <= 4 && (b < 12 || b > 14)) return few;
    return many;
  }

  // ---------- accounts ----------

  function accRow(a) {
    const el = document.createElement('div');
    el.className = 'net-acc pool-acc';
    el.dataset.id = a.id;
    el.innerHTML = `
      <div class="net-top">
        <span class="av" aria-hidden="true"></span>
        <span class="net-mid"><b class="nm"></b><small class="net-st" role="status"><i class="dot"></i><span class="tx"></span></small><span class="when"></span></span>
        <button class="btn ghost ripple net-change pool-now">Сменить сейчас</button>
        <label class="sw" title="Брать выход из пула"><input type="checkbox"><i></i></label>
      </div>`;
    el.querySelectorAll('.ripple').forEach(hvRipple);
    el.querySelector('input').addEventListener('change', async (e) => {
      const on = e.target.checked;
      const acc = snapP.accounts.find((x) => x.id === a.id);
      busy.add(a.id); paintAcc();
      try {
        await invoke('pool_account', { id: a.id, on });
        toast(on ? `${hvQ(acc.name)} берёт выход из пула. Страница откроется заново.` : `${hvQ(acc.name)} больше не в пуле: сеть как раньше.`);
      } catch (err) { e.target.checked = !on; toast(String(err), { error: true }); }
      busy.delete(a.id); paintAcc();
    });
    el.querySelector('.pool-now').addEventListener('click', async () => {
      const acc = snapP.accounts.find((x) => x.id === a.id);
      busy.add(a.id); paintAcc();
      try {
        const changed = await invoke('pool_rotate', { id: a.id });
        toast(changed ? `${hvQ(acc.name)}: новый выход, страница перезагружается.` : `${hvQ(acc.name)}: сменить не на что — ${SHORT[(acc.pool || {}).short] || 'нет свободного выхода'}.`, { error: !changed });
      } catch (err) { toast(String(err), { error: true }); }
      busy.delete(a.id); paintAcc();
    });
    return el;
  }

  function paintAcc() {
    if (!snapP) return;
    const list = $('#poolAcc');
    const have = new Map([...list.children].map((el) => [el.dataset.id, el]));
    let prev = null;
    for (const a of snapP.accounts) {
      let el = have.get(a.id);
      if (!el) el = accRow(a);
      have.delete(a.id);
      if (prev ? prev.nextSibling !== el : list.firstChild !== el) (prev ? prev.after(el) : list.prepend(el));
      prev = el;
      const av = el.querySelector('.av');
      av.style.setProperty('--c', a.color);
      av.textContent = hvInitials(a.name);
      el.querySelector('.nm').textContent = a.name;
      const b = a.pool;
      const on = !!b;
      const sw = el.querySelector('input');
      sw.checked = on;
      sw.disabled = busy.has(a.id) || (!on && !snapP.pool.exits.length);
      sw.setAttribute('aria-label', `${hvQ(a.name)}: брать выход из пула`);
      el.classList.toggle('off', !on);
      const now = el.querySelector('.pool-now');
      now.hidden = !on || !b.exit;
      now.disabled = busy.has(a.id);
      now.toggleAttribute('aria-busy', busy.has(a.id));
      now.setAttribute('aria-label', `Сменить выход ${hvQ(a.name)} сейчас`);
      const st = el.querySelector('.net-st');
      const tx = el.querySelector('.tx');
      const when = el.querySelector('.when');
      when.className = 'when';
      if (!on) {
        st.className = 'net-st off';
        tx.textContent = 'Не в пуле: сеть как в «Прокси и WireGuard»';
        when.textContent = '';
        continue;
      }
      if (!b.exit) {
        st.className = 'net-st bad';
        tx.textContent = `Нет выхода: ${SHORT[b.short] || 'пул пуст'}`;
        when.textContent = '';
        continue;
      }
      const seen = b.seen;
      st.className = 'net-st ' + (seen && seen.error ? 'bad' : seen ? 'ok' : 'wait');
      const where = `${cc(b.country)} · ${b.name}`;
      tx.innerHTML = '';
      tx.append(where);
      if (seen && seen.ip) {
        const ip = document.createElement('span');
        ip.className = 'ip';
        ip.textContent = seen.ip;
        tx.append(' · IP ', ip);
        if (seen.city) tx.append(`, ${seen.city}`);
      } else if (seen && seen.error) tx.append(` · ${seen.error}`);
      else tx.append(' · IP проверяется…');
      if (b.waiting) {
        when.classList.add('wait');
        when.textContent = `Смена ждёт: ${b.waiting}`;
      } else if (b.short === 'none_in_country') {
        when.classList.add('wait');
        when.textContent = `С ${date(b.since)}. ${SHORT.none_in_country[0].toUpperCase() + SHORT.none_in_country.slice(1)}`;
      } else {
        when.textContent = `С ${date(b.since)} · ${b.next ? 'сменится ' + date(b.next) : 'меняется только вручную'}`;
      }
    }
    have.forEach((el) => el.remove());
    $('#poolNoAcc').hidden = snapP.accounts.length > 0;
  }

  // ---------- all exits ----------

  function paintExits(p) {
    $('#poolExitsSum').textContent = `Все выходы (${p.exits.length})`;
    $('#poolExitsBox').hidden = !p.exits.length;
    const list = $('#poolExits');
    list.innerHTML = '';
    const names = new Map(snapP.accounts.map((a) => [a.id, a.name]));
    for (const e of p.exits) {
      const row = document.createElement('div');
      row.className = 'pool-exit';
      const ip = e.seen ? (e.seen.error ? `<span class="ip bad" title="${esc(e.seen.error)}">не отвечает</span>` : `<span class="ip">${esc(e.seen.ip)}</span>`) : '<span class="ip">—</span>';
      const who = e.taken_by ? `<span class="who taken">${esc(names.get(e.taken_by) || '')}</span>` : '<span class="who">свободен</span>';
      row.innerHTML = `<span class="cc${e.country ? '' : ' unk'}" title="${esc(ccTitle(e.country))}">${esc(cc(e.country))}</span>
        <span class="nm">${esc(e.name)}<small>${e.kind === 'wg' ? 'WireGuard' : 'прокси'}</small></span>${ip}${who}
        <button title="Убрать из пула" aria-label="Убрать ${esc(e.name)} из пула">${hvIcon('close')}</button>`;
      row.querySelector('button').addEventListener('click', async () => {
        try { await invoke('pool_remove', { exit: e.id }); } catch (err) { toast(String(err), { error: true }); }
      });
      row.dataset.k = e.id;
      list.append(row);
    }
    hvRowsIn(list); // a new exit comes in
  }

  function esc(s) { return String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c])); }

  function paint() {
    if (!snapP || !snapP.pool) return;
    const p = snapP.pool;
    paintSum(p);
    const days = $('#poolDays');
    if (document.activeElement !== days) days.value = String(p.every_days);
    if (![...days.options].some((o) => o.value === String(p.every_days))) {
      days.add(new Option(`раз в ${p.every_days} дн.`, String(p.every_days)));
      days.value = String(p.every_days);
    }
    $('#poolSame').checked = p.same_country;
    $('#poolCheckAll').disabled = !p.exits.length;
    paintAcc();
    paintExits(p);
  }

  // ---------- adding ----------

  async function add(files, list) {
    msg('Добавляю…');
    try {
      const r = await invoke('pool_add', { files, list });
      const parts = [];
      parts.push(r.added ? `Добавлено: ${r.added}.` : 'Ничего нового не добавлено.');
      if (r.same) parts.push(`Уже были в пуле: ${r.same}.`);
      if (r.errors.length) parts.push(`Не прочитано: ${r.errors.length} — ${r.errors.slice(0, 3).join('; ')}${r.errors.length > 3 ? '…' : ''}`);
      msg(parts.join(' '), r.errors.length && !r.added ? 'bad' : 'good');
      return r;
    } catch (err) { msg(String(err), 'bad'); return null; }
  }

  $('#poolFiles').addEventListener('change', async (e) => {
    const picked = [...(e.target.files || [])];
    e.target.value = '';
    if (!picked.length) return;
    const files = [];
    for (const f of picked) {
      if (f.size > 64 * 1024) continue;
      files.push({ name: f.name, text: await f.text() });
    }
    await add(files, null);
  });

  const paste = $('#poolPaste');
  const pasteBtn = $('#poolPasteBtn');
  function showPaste(on) {
    hvToggle(paste, on);
    pasteBtn.setAttribute('aria-expanded', String(on));
    if (on) $('#poolList').focus(); else pasteBtn.focus();
  }
  pasteBtn.addEventListener('click', () => showPaste(!hvIsShown(paste)));
  $('#poolListCancel').addEventListener('click', () => showPaste(false));
  paste.addEventListener('keydown', (e) => { if (e.key === 'Escape') { e.stopPropagation(); showPaste(false); } });
  $('#poolListAdd').addEventListener('click', async () => {
    const text = $('#poolList').value;
    if (!text.trim()) { $('#poolList').focus(); return msg('Вставьте прокси (по одному в строке) или текст конфига WireGuard.', 'bad'); }
    const r = await add([], text);
    if (r && r.added) { $('#poolList').value = ''; showPaste(false); }
  });

  $('#poolCheckAll').addEventListener('click', async () => {
    try { await invoke('pool_check', { exit: null }); msg('Проверяю IP каждого выхода по очереди: результаты появятся в списке выходов.'); } catch (err) { msg(String(err), 'bad'); }
  });

  async function config() {
    try { await invoke('pool_config', { everyDays: Number($('#poolDays').value), sameCountry: $('#poolSame').checked }); } catch (err) { toast(String(err), { error: true }); }
  }
  $('#poolDays').addEventListener('change', config);
  $('#poolSame').addEventListener('change', config);

  $('#poolClear').addEventListener('click', async () => {
    const n = snapP ? snapP.pool.exits.length : 0;
    const b = $('#poolClear');
    if (!b.dataset.sure) {
      b.dataset.sure = '1';
      b.textContent = `Точно убрать все ${n}?`;
      setTimeout(() => { delete b.dataset.sure; b.textContent = 'Очистить пул'; }, 4000);
      return;
    }
    delete b.dataset.sure;
    b.textContent = 'Очистить пул';
    try { await invoke('pool_remove', { exit: null }); msg('Пул очищен. Аккаунты вернулись к своей сети.'); } catch (err) { msg(String(err), 'bad'); }
  });

  function take(s) { snapP = s; paint(); }
  listen('state', (e) => take(e.payload));
  invoke('state_get').then(take).catch(() => {});
  // «сменится завтра» stays true as time goes
  setInterval(() => { if (!document.hidden) paintAcc(); }, 60000);
})();
