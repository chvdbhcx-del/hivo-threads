// Ctrl+K: find an account by name and open it (as in Hovi Space). Opened from any page: an account
// page reports the keys through its title (src/labels.js → main.rs), the rail and this page directly.
// Typing filters (Latin letters find Cyrillic names too: «al» finds «Алина»), recent first, ↑ ↓,
// Enter opens, Esc closes.
window.hvSwitcher = (() => {
  const LAT = { a: 'а', b: 'б', v: 'в', g: 'г', d: 'д', e: 'е', z: 'з', i: 'и', j: 'й', k: 'к', l: 'л', m: 'м', n: 'н', o: 'о', p: 'п', r: 'р', s: 'с', t: 'т', u: 'у', f: 'ф', h: 'х', c: 'ц', y: 'ы' };
  const MULTI = [['shch', 'щ'], ['sch', 'щ'], ['zh', 'ж'], ['kh', 'х'], ['ch', 'ч'], ['sh', 'ш'], ['yu', 'ю'], ['ya', 'я'], ['yo', 'ё'], ['ts', 'ц']];
  const cyr = (t) => { let s = t.toLowerCase(); for (const [a, b] of MULTI) s = s.split(a).join(b); return s.replace(/[a-z]/g, (c) => LAT[c] || c); };
  const norm = (t) => String(t || '').toLowerCase().replace(/ё/g, 'е');
  // as on the rail tiles: two words → their first letters, one word → its first two
  const ini = (n) => window.hvInitials(n);
  let open = null, opening = false;
  return async function show(solo) {
    if (open) { open.querySelector('input').focus(); return; }
    if (opening) return; // a second Ctrl+K while the accounts are still being read: one finder only
    opening = true;
    let snap;
    try { snap = await invoke('state_get'); } catch (e) { return; } finally { opening = false; }
    const d = document.createElement('dialog'); open = d;
    d.className = 'hv-dialog hv-switch hv-m-modal'; // the family `modal` preset, as hvDialog
    d.innerHTML = '<form method="dialog"><input type="search" placeholder="Найти аккаунт" aria-label="Найти аккаунт" autocomplete="off"><div class="sw-list" role="listbox" aria-label="Аккаунты"></div><p class="sw-hint">↑ ↓ выбрать · Enter открыть · Esc закрыть</p></form>';
    document.body.append(d);
    const inp = d.querySelector('input'); const box = d.querySelector('.sw-list');
    // the open one last, the others as in the rail (the rail is the user's own order)
    const all = snap.accounts.slice().sort((a, b) => (a.id === snap.active) - (b.id === snap.active));
    let shown = []; let sel = 0;
    const paint = () => {
      const q = norm(inp.value.trim());
      shown = !q ? all : all.filter((a) => { const n = norm(a.name); return n.includes(q) || n.includes(norm(cyr(q))); });
      sel = Math.min(sel, Math.max(0, shown.length - 1));
      box.innerHTML = shown.length ? '' : '<p class="sw-none">Не нашлось</p>';
      shown.forEach((a, i) => {
        const r = document.createElement('div'); r.className = 'sw-row' + (i === sel ? ' on' : ''); r.setAttribute('role', 'option'); r.setAttribute('aria-selected', String(i === sel));
        r.innerHTML = `<span class="sw-av"></span><span class="sw-nm"></span><small></small>${a.unread ? `<b class="sw-cnt">${a.unread > 99 ? '99+' : a.unread}</b>` : ''}`;
        r.querySelector('.sw-av').textContent = ini(a.name); r.querySelector('.sw-av').style.setProperty('--c', a.color);
        r.querySelector('.sw-nm').textContent = a.name;
        r.querySelector('small').textContent = a.id === snap.active ? 'открыт' : a.asleep ? 'спит' : '';
        r.addEventListener('mousedown', (e) => { e.preventDefault(); go(a); });
        box.append(r);
      });
      box.querySelector('.on')?.scrollIntoView({ block: 'nearest' });
    };
    let closing = false;
    const close = async (fromSelect) => {
      if (closing) return; closing = true;
      await hvLeave(d, 'hv-m-out', 220); d.close(); d.remove(); open = null;
      if (!fromSelect && solo && snap.accounts.length) invoke('panel_close').catch(() => {});
    };
    const go = (a) => { invoke('account_select', { id: a.id }).catch(() => {}); close(true); };
    inp.addEventListener('input', () => { sel = 0; paint(); });
    inp.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); if (shown.length) sel = (sel + (e.key === 'ArrowDown' ? 1 : shown.length - 1)) % shown.length; paint(); }
      else if (e.key === 'Enter') { e.preventDefault(); if (shown[sel]) go(shown[sel]); }
    });
    d.addEventListener('cancel', (e) => { e.preventDefault(); close(false); });
    d.addEventListener('click', (e) => { if (e.target === d) close(false); });
    paint();
    d.showModal(); inp.focus();
  };
})();
document.addEventListener('keydown', (e) => {
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey && e.code === 'KeyK') { e.preventDefault(); window.hvSwitcher(false); }
}, true);
