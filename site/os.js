// Which computer the page shows Clawdy on: the visitor's own, or the one picked in the header.
// In <head>, before the page is drawn, so the texts do not change in front of the reader.
(() => {
  let picked = null;
  try { picked = localStorage.getItem('clawdy-os'); } catch { /* blocked */ }
  const mac = picked ? picked === 'mac' : /Mac|iPhone|iPad/.test(navigator.userAgent);
  document.documentElement.dataset.os = mac ? 'mac' : 'windows';
})();
