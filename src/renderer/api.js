// Bridge between the interface (app.js) and the native part (src-tauri).
// app.js only ever talks to window.api.
(() => {
  const { invoke } = window.__TAURI__.core;

  // Shrinks a picked image to at most `max` pixels and returns it as a PNG data URL
  function shrinkImage(dataUrl, max) {
    return new Promise((resolve) => {
      const img = new Image();
      img.onload = () => {
        const factor = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight));
        const canvas = document.createElement('canvas');
        canvas.width = Math.max(1, Math.round(img.naturalWidth * factor));
        canvas.height = Math.max(1, Math.round(img.naturalHeight * factor));
        const ctx = canvas.getContext('2d');
        ctx.imageSmoothingQuality = 'high';
        ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
        resolve(canvas.toDataURL('image/png'));
      };
      img.onerror = () => resolve(null);
      img.src = dataUrl;
    });
  }

  window.api = {
    getState: () => invoke('get_state'),
    saveProjects: (projects) => invoke('save_projects', { projects }),
    openUrls: (urls, opts) => invoke('open_urls', { urls, newWindow: !!(opts && opts.newWindow) }),
    openItems: (items) => invoke('open_items', { items }),
    pickPath: (kind) => invoke('pick_path', { kind }),
    setPin: (value) => invoke('set_pin', { value: !!value }),
    setLock: (value) => invoke('set_lock', { value: !!value }),
    setAutostart: (value) => invoke('set_autostart', { value: !!value }),
    setLanguage: (value) => invoke('set_language', { value }),
    setScheme: (value) => invoke('set_scheme', { value }),
    setOnboarded: (value) => invoke('set_onboarded', { value: !!value }),
    pickLogo: async () => {
      const original = await invoke('pick_logo');
      if (!original) return null;
      const dataUrl = await shrinkImage(original, 128);
      if (!dataUrl) return null;
      return invoke('add_logo', { dataUrl });
    },
    getFavicon: (hostname) => invoke('get_favicon', { hostname }),
    readBookmarks: () => invoke('read_bookmarks'),
    exportFile: () => invoke('export_file'),
    exportHtml: () => invoke('export_html'),
    importFile: () => invoke('import_pick'),
    importFinish: (includeTerminals) => invoke('import_finish', { includeTerminals: !!includeTerminals }),
    importCancel: () => invoke('import_cancel'),
    openExternal: (url) => invoke('open_external', { url }),
    startDrag: () => invoke('start_drag'),
    hideWindow: () => invoke('hide_window'),
    quit: () => invoke('quit_app')
  };
})();
