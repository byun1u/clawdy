// Tabs appear only with script; without it every panel shows in order.
// While nobody has picked a tab, the next one opens when the shown GIF has played once
// (data-ms = its length); the first click or key press stops that for good.
document.querySelectorAll('[data-switch]').forEach((sw) => {
  const list = sw.querySelector('[role="tablist"]');
  const tabs = [...list.querySelectorAll('[role="tab"]')];
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  let auto = !still, timer = 0, current = 0, visible = false, runs = 0;
  const panelOf = (t) => document.getElementById(t.getAttribute('aria-controls'));
  // A new <img> starts its GIF from the first frame (the same element would go on mid-way).
  const restart = (panel) => {
    const img = panel.querySelector('img');
    if (!img) return;
    const fresh = img.cloneNode();
    fresh.loading = 'eager';
    fresh.src = img.src.split('#')[0] + '#' + (++runs);
    img.replaceWith(fresh);
  };
  const show = (i, fromStart) => {
    current = (i + tabs.length) % tabs.length;
    tabs.forEach((x, k) => {
      const on = k === current;
      x.setAttribute('aria-selected', String(on));
      x.tabIndex = on ? 0 : -1;
      panelOf(x).hidden = !on;
    });
    if (fromStart) restart(panelOf(tabs[current]));
    schedule();
  };
  const schedule = () => {
    clearTimeout(timer);
    if (!auto || !visible || document.hidden) return;
    const ms = Number(panelOf(tabs[current]).dataset.ms) || 6000;
    timer = setTimeout(() => show(current + 1, true), ms);
  };
  const pick = (i) => { auto = false; clearTimeout(timer); show(i, true); };
  tabs.forEach((t, i) => {
    t.addEventListener('click', () => pick(i));
    t.addEventListener('keydown', (e) => {
      const d = e.key === 'ArrowRight' ? 1 : e.key === 'ArrowLeft' ? -1 : 0;
      if (!d) return;
      pick(i + d); tabs[current].focus();
    });
  });
  // Play only while the section is on screen and the page is in front.
  new IntersectionObserver((es) => {
    const was = visible;
    visible = es.some((e) => e.isIntersecting);
    if (visible && !was && auto) show(current, true); else if (!visible) clearTimeout(timer);
  }, { threshold: 0.4 }).observe(sw);
  document.addEventListener('visibilitychange', () => (document.hidden ? clearTimeout(timer) : schedule()));
  list.hidden = false;
  sw.classList.add('is-tabbed');
  show(0, false);
});
