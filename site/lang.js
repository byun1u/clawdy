// Which language to open (only on the English page, the site's front door; /uk/ never redirects):
// 1. the language picked with the switch; 2. the browser's first language; 3. the country of the
// visitor's IP address, asked from GeoJS only when the first two say nothing: Ukraine → Ukrainian.
// No answer in 1.5 s: English stays. Search engines get both pages through hreflang.
(() => {
  const read = (store, key) => { try { return window[store].getItem(key); } catch { return null; } };
  const write = (store, key, value) => { try { window[store].setItem(key, value); } catch { /* blocked */ } };
  const toUkrainian = () => location.replace('uk/' + location.search + location.hash);

  document.addEventListener('click', (e) => {
    const link = e.target.closest?.('a[data-lang]');
    if (link) write('localStorage', 'clawdy-lang', link.dataset.lang);
  });
  if (document.documentElement.lang !== 'en') return;

  const picked = read('localStorage', 'clawdy-lang');
  if (picked === 'uk') return toUkrainian();
  if (picked === 'en' || document.referrer.startsWith(new URL('uk/', location.href).href)) return;
  if (/^uk\b/i.test(navigator.language || '')) return toUkrainian();

  const known = read('sessionStorage', 'clawdy-country');
  if (known) { if (known === 'UA') toUkrainian(); return; }
  if (!window.AbortSignal?.timeout) return;
  fetch('https://get.geojs.io/v1/ip/country', {
    signal: AbortSignal.timeout(1500), credentials: 'omit', referrerPolicy: 'no-referrer',
  })
    .then((r) => (r.ok ? r.text() : ''))
    .then((t) => {
      const country = t.trim();
      if (!/^[A-Z]{2}$/.test(country)) return;
      write('sessionStorage', 'clawdy-country', country);
      // not when the visitor has picked English meanwhile
      if (country === 'UA' && read('localStorage', 'clawdy-lang') !== 'en') toUkrainian();
    })
    .catch(() => {});
})();
