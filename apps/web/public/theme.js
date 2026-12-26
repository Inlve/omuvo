(() => {
  const key = 'omuvo.theme';
  const media = matchMedia('(prefers-color-scheme: dark)');
  const native = window.omuvoNativeTheme;
  const listeners = new Set();
  let preference;

  function apply(value) {
    preference = value === 'light' || value === 'system' ? value : 'dark';
    const resolved = preference === 'system' ? (media.matches ? 'dark' : 'light') : preference;
    document.documentElement.dataset.theme = resolved;
    document.querySelector('meta[name="color-scheme"]').content = resolved;
    for (const listener of listeners) listener();
  }

  function restore() {
    try {
      apply(localStorage.getItem(key) ?? native?.initial);
    } catch {
      apply(native?.initial);
    }
  }

  restore();
  media.addEventListener('change', () => {
    if (preference === 'system') apply(preference);
  });
  window.addEventListener('storage', (event) => {
    if (event.key === key || event.key === null) restore();
  });
  window.omuvoAppearance = {
    current: () => preference,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    set(value) {
      apply(value);
      native?.set(preference);
      try {
        localStorage.setItem(key, preference);
      } catch {
        return;
      }
    },
  };
})();
