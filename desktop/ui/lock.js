// «Блокировка»: the page over the whole window while the app is locked (lock.rs: cover / lock_open).
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const form = $('lk'), note = $('lkNote'), go = $('lkGo');
const { el, input } = hvPass('Пароль');
$('lkField').append(el);
hvRipple(go);

let busy = false, until = 0, timer = 0, caps = false;

function say(text, bad = false) {
  note.textContent = text;
  note.classList.toggle('bad', bad);
  if (bad) input.setAttribute('aria-invalid', 'true'); else input.removeAttribute('aria-invalid');
}
const hint = () => say(caps ? 'Включён Caps Lock' : '');

// too many wrong passwords: the seconds run down, then the field takes the next try
function wait(sec) {
  until = Date.now() + sec * 1000;
  clearInterval(timer);
  const tick = () => {
    const n = Math.ceil((until - Date.now()) / 1000);
    go.disabled = n > 0;
    if (n > 0) return say(`Слишком много попыток, подождите ${n} с`, true);
    clearInterval(timer);
    until = 0;
    hint();
  };
  timer = setInterval(tick, 500);
  tick();
}

form.addEventListener('submit', async (e) => {
  e.preventDefault();
  if (busy || until || !input.value) { input.focus(); return; }
  busy = true;
  go.disabled = true;
  go.setAttribute('aria-busy', 'true');
  let error = null;
  try { await invoke('lock_open', { password: input.value }); } catch (err) { error = err; }
  busy = false;
  go.disabled = false;
  go.removeAttribute('aria-busy');
  input.value = '';
  if (error === null) { form.classList.add('leaving'); return; } // the app takes this page away
  hvShake(input);
  const n = hvPassWait(error);
  if (n) wait(n); else say(String(error), true);
  input.focus();
});

input.addEventListener('input', () => { if (!until) hint(); });
for (const type of ['keydown', 'keyup']) {
  document.addEventListener(type, (e) => {
    const on = !!(e.getModifierState && e.getModifierState('CapsLock'));
    if (on === caps) return;
    caps = on;
    if (!until && !note.classList.contains('bad')) hint();
  });
}
document.addEventListener('contextmenu', (e) => { if (e.target !== input) e.preventDefault(); });
// a click anywhere and the window coming back lead to the field
document.addEventListener('pointerup', (e) => { if (!e.target.closest('button, input')) input.focus(); });
window.addEventListener('focus', () => input.focus());
listen('lock-focus', () => input.focus());
input.focus();
