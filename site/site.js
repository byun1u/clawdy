// Windows or Mac (os.js has chosen one). Every GIF has its Mac twin in data-mac; the style sheet
// moves the texts and the buttons. A GIF on screen gives way to its twin softly: the twin is loaded
// first, laid over it and faded in. The others are just changed.
{
  const root = document.documentElement;
  const box = document.querySelector('.os');
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  let turn = 0;
  const pictures = () => [...document.querySelectorAll('img[data-mac]:not(.is-coming)')];
  pictures().forEach((img) => { img.dataset.win = img.getAttribute('src'); img.dataset.winAlt = img.alt; });
  const wanted = (img, os) => (os === 'mac' ? [img.dataset.mac, img.dataset.macAlt] : [img.dataset.win, img.dataset.winAlt]);
  const onScreen = (img) => {
    const r = img.getBoundingClientRect();
    return r.height > 0 && r.bottom > 0 && r.top < innerHeight;
  };
  const fade = async (img, src, alt, mine) => {
    const twin = img.cloneNode();
    twin.className = 'is-coming';
    twin.loading = 'eager';
    twin.alt = alt;
    twin.src = src + '#os' + mine; // a new address: it plays from the first frame
    try { await twin.decode(); } catch { /* shown as it is */ }
    if (mine !== turn) return;
    if (!img.isConnected) { paint(false); return; } // the tab was changed meanwhile
    img.after(twin);
    try { await twin.animate({ opacity: [0, 1] }, { duration: 480, easing: 'ease-in-out' }).finished; } catch { /* taken away */ }
    if (mine !== turn) return;
    if (!twin.isConnected) { paint(false); return; } // its tab started again: the picture there is the old one
    twin.className = '';
    img.remove();
  };
  const paint = (soft) => {
    const mine = ++turn;
    const os = root.dataset.os;
    box.querySelectorAll('button').forEach((b) => b.setAttribute('aria-pressed', String(b.dataset.pick === os)));
    document.querySelectorAll('img.is-coming').forEach((img) => img.remove());
    pictures().forEach((img) => {
      const [src, alt] = wanted(img, os);
      if (img.src.split('#')[0] === new URL(src, document.baseURI).href) return;
      if (soft && !still && onScreen(img)) fade(img, src, alt, mine);
      else { img.src = src; img.alt = alt; }
    });
  };
  // the twins on screen are fetched as soon as the pointer or the focus comes to the switch
  const fetchTwins = () => pictures().filter(onScreen).forEach((img) => {
    new Image().src = wanted(img, root.dataset.os === 'mac' ? 'windows' : 'mac')[0];
  });
  box.addEventListener('pointerenter', fetchTwins);
  box.addEventListener('focusin', fetchTwins);
  box.addEventListener('click', (e) => {
    const pick = e.target.closest('button')?.dataset.pick;
    if (!pick || pick === root.dataset.os) return;
    root.dataset.os = pick;
    try { localStorage.setItem('clawdy-os', pick); } catch { /* blocked */ }
    paint(true);
    document.dispatchEvent(new Event('clawdy-os'));
  });
  box.hidden = false;
  paint(false);
}

// A download button: the file comes while the page stays (GitHub sends it as an attachment, so no tab
// is needed), and the page goes to the steps for that system: on a phone they are one under the other.
document.addEventListener('click', (e) => {
  const get = e.target.closest('a[data-get]');
  if (!get?.href.includes('/releases/download/') || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
  const install = document.getElementById('install');
  const steps = document.getElementById(get.dataset.get);
  const beside = steps.offsetTop === install.querySelector('.how').offsetTop;
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  (beside ? install : steps).scrollIntoView({ behavior: still ? 'instant' : 'smooth' });
});

// The language list closes on a click elsewhere and on Escape. The other language opens at the same
// place of the page; its page and heading font are fetched when the list opens, so nothing jumps.
{
  const lang = document.querySelector('.lang');
  const PLACE = 'clawdy-place';
  const sections = () => [...document.querySelectorAll('main > section')];
  try {
    const place = JSON.parse(sessionStorage.getItem(PLACE) || 'null');
    sessionStorage.removeItem(PLACE);
    const section = place && sections()[place.n];
    if (section) {
      history.scrollRestoration = 'manual';
      scrollTo({ top: section.offsetTop + place.part * section.offsetHeight, behavior: 'instant' });
      addEventListener('load', () => { history.scrollRestoration = 'auto'; }, { once: true });
      if (place.tab) document.getElementById(place.tab)?.setAttribute('data-first', '');
    }
  } catch { /* blocked: the page opens at its top */ }
  lang.addEventListener('click', (e) => {
    const link = e.target.closest('a[data-lang]');
    if (!link || e.ctrlKey || e.metaKey || e.shiftKey) return;
    if (link.dataset.lang === document.documentElement.lang) { e.preventDefault(); lang.open = false; return; }
    const all = sections();
    const n = Math.max(0, all.findLastIndex((s) => s.offsetTop <= scrollY));
    const part = (scrollY - all[n].offsetTop) / all[n].offsetHeight;
    const tab = document.querySelector('[role="tab"][aria-selected="true"]')?.id;
    try { sessionStorage.setItem(PLACE, JSON.stringify({ n, part, tab })); } catch { /* blocked */ }
    lang.open = false;
  });
  lang.addEventListener('toggle', async () => {
    const link = lang.open && lang.querySelector('a:not([aria-current])');
    if (!link || link.dataset.ready) return;
    link.dataset.ready = 'yes';
    try {
      const page = new DOMParser().parseFromString(await (await fetch(link.href)).text(), 'text/html');
      const font = page.querySelector('link[rel="stylesheet"][href*="fonts.googleapis.com"]').cloneNode();
      font.onload = () => {
        const family = new URL(font.href).searchParams.get('family').split(':')[0];
        document.fonts.load(`700 40px "${family}"`, page.querySelector('h1').textContent).catch(() => {});
      };
      document.head.append(font);
    } catch { /* the page opens without it, a little less smoothly */ }
  });
  document.addEventListener('click', (e) => { if (!lang.contains(e.target)) lang.open = false; });
  lang.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !lang.open) return;
    lang.open = false;
    lang.querySelector('summary').focus();
  });
}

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
    const img = panel.querySelector('img:not(.is-coming)');
    if (!img) return;
    panel.querySelectorAll('img.is-coming').forEach((x) => x.remove());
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
    const d = panelOf(tabs[current]).dataset;
    const ms = Number((document.documentElement.dataset.os === 'mac' && d.macMs) || d.ms) || 6000;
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
  document.addEventListener('clawdy-os', schedule);
  list.hidden = false;
  sw.classList.add('is-tabbed');
  show(Math.max(0, tabs.findIndex((t) => t.hasAttribute('data-first'))), false);
});
