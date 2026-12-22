// «Группы аккаунтов» in the settings: a name and a colour, which accounts are in it, its notifications and its own
// quiet hours. The app keeps the list (groups.rs, Groups.kt) and shows one group on the rail when it is picked there.
(() => {
  const box = $('#grList');
  const COLORS = ['#7B61FF', '#F7891F', '#00A3BF', '#E53935', '#8E44AD', '#E91E63', '#5C6BC0', '#00A884'];
  const MAX = 20;
  let list = [], accounts = [];
  let focusNew = null;

  const save = () => invoke('groups_set', { list }).catch((e) => toast(String(e), { error: true }));
  const by = (id) => list.find((g) => g.id === id);
  const of = (acc) => list.find((g) => g.accounts.includes(acc));

  function change(id, patch) {
    const g = by(id);
    if (!g) return;
    Object.assign(g, patch);
    paint();
    save();
  }

  function row(g) {
    const id = g.id;
    const el = document.createElement('div');
    el.className = 'gr';
    el.dataset.id = id;
    el.setAttribute('role', 'listitem');
    el.innerHTML = `
      <div class="gr-head">
        <label class="gr-dot" title="Изменить цвет"><input type="color" aria-label="Цвет группы"></label>
        <input class="name" maxlength="32" spellcheck="false" aria-label="Название группы">
        <button class="ico-btn" data-d="-1" title="Выше">${hvIcon('up')}</button>
        <button class="ico-btn" data-d="1" title="Ниже">${hvIcon('down')}</button>
        <button class="ico-btn gr-rm" title="Удалить группу">${hvIcon('trash')}</button>
      </div>
      <div class="gr-acc" role="group"></div>
      ${window.hvGroupsPlain ? '' : `<label class="row sw"><span><b>Уведомления</b></span><input type="checkbox" data-g="notify"><i></i></label>
      <label class="row sw"><span><b>Свои тихие часы</b><small class="gr-q"></small></span><input type="checkbox" data-g="quiet"><i></i></label>
      <div class="n-hours gr-hours" data-m="drop" hidden>
        <label class="fld"><span>С</span><input type="text" class="net-field n-time" data-g="quiet_from" inputmode="numeric" maxlength="5" placeholder="22:00" autocomplete="off"></label>
        <label class="fld"><span>До</span><input type="text" class="net-field n-time" data-g="quiet_to" inputmode="numeric" maxlength="5" placeholder="08:00" autocomplete="off"></label>
      </div>`}`;
    const name = el.querySelector('.name');
    name.addEventListener('change', () => { if (name.value.trim()) change(id, { name: name.value.trim() }); else name.value = by(id)?.name || ''; });
    name.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); name.blur(); } });
    el.querySelector('[type=color]').addEventListener('change', (e) => change(id, { color: e.target.value }));
    el.querySelectorAll('[data-g]').forEach((f) => f.addEventListener('change', () => change(id, { [f.dataset.g]: f.type === 'checkbox' ? f.checked : f.value })));
    el.querySelectorAll('[data-d]').forEach((b) => b.addEventListener('click', () => {
      const i = list.findIndex((x) => x.id === id), j = i + Number(b.dataset.d);
      if (i < 0 || j < 0 || j >= list.length) return;
      [list[i], list[j]] = [list[j], list[i]];
      paint();
      save();
      if (b.disabled) name.focus({ preventScroll: true }); // the first and the last place: this arrow ends here
    }));
    el.querySelector('.gr-rm').addEventListener('click', async () => {
      const cur = by(id);
      if (!cur || !await hvDialog({ title: `Удалить группу ${hvQ(cur.name)}?`, text: 'Её аккаунты останутся, но без группы.', ok: 'Удалить', danger: true })) return;
      list = list.filter((x) => x.id !== id);
      paint();
      save();
      $('#grAdd').focus({ preventScroll: true });
    });
    return el;
  }

  function chips(el, g) {
    const box = el.querySelector('.gr-acc');
    const kept = new Map([...box.children].map((c) => [c.dataset.id, c]));
    let prev = null;
    for (const a of accounts) {
      let c = kept.get(a.id);
      kept.delete(a.id);
      if (!c) {
        c = document.createElement('button');
        c.type = 'button';
        c.className = 'gr-chip';
        c.dataset.id = a.id;
        c.append(document.createElement('i'), document.createElement('b'));
        c.addEventListener('click', () => {
          const cur = by(g.id);
          if (!cur) return;
          const inside = cur.accounts.includes(a.id);
          for (const x of list) x.accounts = x.accounts.filter((y) => y !== a.id);
          if (!inside) cur.accounts.push(a.id);
          paint();
          save();
        });
      }
      const on = g.accounts.includes(a.id), other = on ? null : of(a.id);
      c.style.setProperty('--c', a.color);
      c.lastChild.textContent = a.name;
      c.classList.toggle('on', on);
      c.classList.toggle('else', !!other);
      c.setAttribute('aria-pressed', String(on));
      c.title = other ? `Сейчас в группе ${hvQ(other.name)}` : '';
      if (prev ? prev.nextSibling !== c : box.firstChild !== c) (prev ? prev.after(c) : box.prepend(c));
      prev = c;
    }
    kept.forEach((c) => c.remove());
    box.setAttribute('aria-label', `Аккаунты группы ${hvQ(g.name)}`);
  }

  function paint() {
    const rows = () => [...box.children].filter((el) => !el.classList.contains('leaving'));
    const slide = hvFlip(rows);
    const have = new Map(rows().map((el) => [el.dataset.id, el]));
    const f = document.activeElement;
    let prev = null;
    list.forEach((g, i) => {
      let el = have.get(g.id);
      if (!el) el = row(g);
      have.delete(g.id);
      if (prev ? prev.nextSibling !== el : box.firstChild !== el) (prev ? prev.after(el) : box.prepend(el));
      prev = el;
      el.style.setProperty('--c', g.color);
      el.querySelector('[type=color]').value = g.color.toLowerCase();
      const name = el.querySelector('.name');
      if (document.activeElement !== name) name.value = g.name;
      el.querySelector('[data-d="-1"]').disabled = i === 0;
      el.querySelector('[data-d="1"]').disabled = i === list.length - 1;
      el.querySelectorAll('[data-d]').forEach((b) => { b.hidden = list.length < 2; b.setAttribute('aria-label', `Переместить группу ${hvQ(g.name)} ${b.dataset.d < 0 ? 'выше' : 'ниже'}`); });
      el.querySelector('.gr-rm').setAttribute('aria-label', `Удалить группу ${hvQ(g.name)}`);
      chips(el, g);
      const q = el.querySelector('.gr-q');
      if (q) {
        el.querySelectorAll('[data-g]').forEach((x) => {
          if (x.type === 'checkbox') x.checked = !!g[x.dataset.g];
          else if (document.activeElement !== x) x.value = g[x.dataset.g];
        });
        q.textContent = g.quiet ? 'Общие тихие часы для этой группы не действуют.' : 'Сейчас действуют общие тихие часы.';
        const quiet = el.querySelector('[data-g=quiet]').closest('.row');
        quiet.hidden = !g.notify;
        el.querySelector('.gr-hours').hidden = !g.notify || !g.quiet;
      }
      if (focusNew === g.id) { focusNew = null; name.focus(); name.select(); }
    });
    if (f && f.isConnected && f !== document.activeElement && box.contains(f) && !f.disabled) f.focus({ preventScroll: true });
    slide();
    have.forEach((el) => {
      el.inert = true;
      hvLeave(el, 'leaving', 260).then(() => { const up = hvFlip(rows); el.remove(); up(); });
    });
    $('#grNone').hidden = list.length > 0;
    $('#grAdd').hidden = list.length >= MAX;
  }

  $('#grAdd').addEventListener('click', () => {
    let n = list.length + 1;
    while (list.some((g) => g.name === 'Группа ' + n)) n += 1;
    const used = list.map((g) => g.color.toUpperCase());
    focusNew = 'g' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6);
    list.push({ id: focusNew, name: 'Группа ' + n, color: COLORS.find((c) => !used.includes(c)) || COLORS[0], accounts: [], notify: true, quiet: false, quiet_from: '22:00', quiet_to: '08:00' });
    paint();
    save();
  });

  function state(st) {
    if (!st || !st.groups) return;
    accounts = st.accounts;
    list = structuredClone(st.groups.list);
    paint();
  }
  window.hvGroupsState = state;
  listen('state', (e) => state(e.payload));
  invoke('state_get').then(state).catch(() => {});
})();
