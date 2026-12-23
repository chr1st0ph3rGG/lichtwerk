export function createSelection() {
  let active = $state(false);
  let ids = $state(new Set());
  let anchor = null;

  function clear() {
    ids = new Set();
    anchor = null;
  }

  function stop() {
    active = false;
    clear();
  }

  function select(items, item, extend) {
    const updated = new Set(ids);
    const from = anchor === null ? -1 : items.findIndex((entry) => entry.id === anchor);
    if (extend && from !== -1) {
      const to = items.findIndex((entry) => entry.id === item.id);
      for (const entry of items.slice(Math.min(from, to), Math.max(from, to) + 1)) updated.add(entry.id);
    } else {
      if (updated.has(item.id)) updated.delete(item.id);
      else updated.add(item.id);
      anchor = item.id;
    }
    ids = updated;
  }

  function selectLoaded(items) {
    ids = new Set(items.map((item) => item.id));
    anchor = null;
  }

  function handleKey(event, items) {
    if (!active) return;
    if (event.key === 'Escape') {
      stop();
    } else if (
      (event.ctrlKey || event.metaKey) &&
      event.key.toLowerCase() === 'a' &&
      !event.target.closest?.('input, textarea, select, [contenteditable]')
    ) {
      event.preventDefault();
      selectLoaded(items);
    }
  }

  return {
    get active() {
      return active;
    },
    get ids() {
      return ids;
    },
    start() {
      active = true;
    },
    clear,
    stop,
    select,
    selectLoaded,
    handleKey
  };
}
