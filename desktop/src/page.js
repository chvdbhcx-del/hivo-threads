// Runs in the top frame of every account page before Threads' own code. It reads nothing of the page.
(() => {
  'use strict';
  if (window.top !== window) return;

  // The account was opened: its page slides in, like the app's own screens (ui/motion.css).
  const calm = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  Object.defineProperty(window, '__hvEnter', {
    value: () => {
      if (calm() || !document.body || !document.body.animate) return;
      document.body.animate(
        [{ opacity: 0, transform: 'translateX(-24px)' }, { opacity: 1, transform: 'none' }],
        { duration: 360, easing: 'cubic-bezier(.2, 0, 0, 1)' },
      );
    },
  });

  // Ctrl+K: the account finder. The app hears it through the title, which is put back at once.
  window.addEventListener('keydown', (e) => {
    if (e.code !== 'KeyK' || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey || !e.isTrusted) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    const title = document.title;
    if (title.startsWith('\u2063')) return;
    document.title = '\u2063HVK:' + Date.now();
    setTimeout(() => { if (document.title.startsWith('\u2063HVK:')) document.title = title; }, 30);
  }, true);
})();
