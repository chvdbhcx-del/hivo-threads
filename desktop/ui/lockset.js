// «Блокировка» in the settings: sets, changes and removes the password (lock.rs keeps only its hash).
(() => {
  const MIN = 4;
  // One dialog for the three: the fields it asks for, then `send`. It stays open while the answer is an error.
  function ask({ title, text = '', ok, fields, send, danger = false }) {
    const d = document.createElement('dialog');
    d.className = 'hv-dialog hv-m-modal';
    d.innerHTML = '<form><h3 id="lsTitle"></h3><p></p><div class="ls-f"></div><p class="hv-pass-note" role="alert"></p><div class="hv-dialog-btns"><button type="button" class="btn ghost">Отмена</button><button class="btn"></button></div></form>';
    d.setAttribute('aria-labelledby', 'lsTitle');
    const $$ = (s) => d.querySelector(s);
    $$('h3').textContent = title;
    $$('p').textContent = text;
    $$('p').hidden = !text;
    const note = $$('.hv-pass-note'), yes = $$('.hv-dialog-btns .btn:not(.ghost)');
    yes.textContent = ok;
    yes.classList.toggle('danger', danger);
    const f = {};
    for (const k of fields) {
      f[k] = hvPass({ current: 'Текущий пароль', fresh: 'Новый пароль', again: 'Повторите пароль' }[k], { auto: k === 'current' ? 'current-password' : 'new-password' });
      if (k === 'fresh' && !fields.includes('current')) f[k].el.firstChild.textContent = 'Пароль';
      $$('.ls-f').append(f[k].el);
    }
    const fail = (field, msg) => {
      note.textContent = msg;
      note.classList.add('bad');
      for (const k of fields) f[k].input.removeAttribute('aria-invalid');
      if (field) { f[field].input.setAttribute('aria-invalid', 'true'); hvShake(f[field].input); f[field].input.focus(); }
    };
    let closing = false;
    const close = async () => {
      if (closing) return;
      closing = true;
      await hvLeave(d, 'leaving', 220);
      d.close();
      d.remove();
    };
    d.querySelector('.ghost').addEventListener('click', close);
    d.addEventListener('cancel', (e) => { e.preventDefault(); close(); });
    d.addEventListener('input', () => { note.textContent = ''; note.classList.remove('bad'); });
    d.querySelector('form').addEventListener('submit', async (e) => {
      e.preventDefault();
      if (yes.disabled) return;
      const v = (k) => (f[k] ? f[k].input.value : '');
      if (f.current && !v('current')) return fail('current', 'Введите текущий пароль');
      if (f.fresh && [...v('fresh')].length < MIN) return fail('fresh', `Не короче ${MIN} символов`);
      if (f.again && v('fresh') !== v('again')) return fail('again', 'Пароли не совпадают');
      yes.disabled = true;
      yes.setAttribute('aria-busy', 'true');
      try {
        await send({ current: v('current'), password: v('fresh') });
        close();
      } catch (err) {
        fail(f.current ? 'current' : 'fresh', hvPassError(err));
      } finally {
        yes.disabled = false;
        yes.removeAttribute('aria-busy');
      }
    });
    document.body.append(d);
    d.showModal();
    f[fields[0]].input.focus();
  }

  const FORGOT = 'Забытый пароль не восстановить: тогда придётся ' + (window.hvDevice === 'телефоне'
    ? 'удалить Hivo Threads с телефона и установить заново.' : 'удалить файл lock.json в папке данных Hivo Threads.');
  $('#lockSet').addEventListener('click', () => ask({ title: 'Пароль на Hivo Threads', text: FORGOT, ok: 'Сохранить', fields: ['fresh', 'again'],
    send: async ({ password }) => { await invoke('lock_set', { password, current: '' }); toast('Блокировка включена'); } }));
  $('#lockChange').addEventListener('click', () => ask({ title: 'Сменить пароль', text: FORGOT, ok: 'Сохранить', fields: ['current', 'fresh', 'again'],
    send: async ({ password, current }) => { await invoke('lock_set', { password, current }); toast('Пароль изменён'); } }));
  $('#lockOff').addEventListener('click', () => ask({ title: 'Выключить блокировку?', ok: 'Выключить', danger: true, fields: ['current'],
    send: async ({ current }) => { await invoke('lock_off', { current }); toast('Блокировка выключена'); } }));
  $('#lockNow').addEventListener('click', () => invoke('lock_now').catch(() => {}));
  $('#lockAuto').addEventListener('change', (e) => invoke('lock_auto', { minutes: Number(e.target.value) }).catch((err) => toast(String(err), { error: true })));

  function render(st) {
    const lock = (st && st.lock) || { on: false, auto: 0 };
    $('#lockOn').hidden = !lock.on;
    $('#lockSet').hidden = lock.on;
    $('#lockAuto').value = String(lock.auto);
  }
  listen('state', (e) => render(e.payload));
  invoke('state_get').then(render).catch(() => {});
})();
