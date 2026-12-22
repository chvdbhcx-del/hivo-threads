// Hivo family settings layout: on a wide window the settings page gets the list of its sections on the left and the
// section on the right, as in Hivogram's settings. The list is built from the page's own cards (their h2 / first
// title), a click scrolls to the card, scrolling marks the card in view. Only on the plain settings page: the module
// pages keep their own layout.
(() => {
  const page = document.getElementById('page');
  if (!page) return;
  const nav = document.createElement('nav');
  nav.className = 'hv-nav';
  nav.setAttribute('aria-label', 'Разделы настроек');
  document.body.classList.add('hv-has-nav');
  page.before(nav);
  let items = [];
  const titleOf = (card) => {
    const h = card.querySelector(':scope > h2, :scope > .row b');
    return h ? h.textContent.trim() : '';
  };
  // the section's own icon as its card shows it (the family's filled shape when it has one, settings.js draws it)
  const iconOf = (card) => {
    const svg = card.querySelector(':scope > h2[data-icon] > svg, :scope > .row [data-icon] > svg');
    if (svg) { const c = svg.cloneNode(true); c.setAttribute('class', svg.getAttribute('class') || 'icon'); return c.outerHTML; }
    const el = card.querySelector(':scope > h2[data-icon], :scope > .row [data-icon]');
    return window.hvIcon ? hvIcon(el ? el.dataset.icon : 'gear') : '';
  };
  function build() {
    const cards = [...page.querySelectorAll(':scope > section.card[id]')].filter((c) => !c.hidden && titleOf(c));
    nav.innerHTML = '';
    items = cards.map((card) => {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'hv-nav-item';
      b.innerHTML = iconOf(card) + '<span></span>';
      b.querySelector('span').textContent = titleOf(card);
      b.addEventListener('click', () => {
        if (card.id === 'aiLink') { card.querySelector('button')?.click(); return; }
        card.scrollIntoView({ behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth', block: 'start' });
        mark(card);
        if (window.hvFlash) hvFlash(card); // the section that was picked gets a short accent wash
      });
      nav.append(b);
      return { card, b };
    });
    spy();
  }
  function mark(card) { for (const it of items) it.b.classList.toggle('on', it.card === card); }
  function spy() {
    const top = page.getBoundingClientRect().top + 24;
    let cur = items[0];
    for (const it of items) if (it.card.getBoundingClientRect().top <= top) cur = it;
    if (page.scrollTop + page.clientHeight >= page.scrollHeight - 2 && items.length) cur = items[items.length - 1];
    if (cur) mark(cur.card);
  }
  page.addEventListener('scroll', spy, { passive: true });
  build();
  // cards show and hide with the state (pool, calls…): rebuild when the page changes
  new MutationObserver(() => { clearTimeout(build.t); build.t = setTimeout(build, 120); })
    .observe(page, { subtree: true, attributes: true, attributeFilter: ['hidden'], childList: true });
})();
