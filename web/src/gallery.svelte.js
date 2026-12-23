import { untrack } from 'svelte';
import { api } from './api.svelte.js';
import { profileView } from './profileView.svelte.js';
import { route } from './router.svelte.js';

export function createGallery({ enabled, activeTag, onReload, setError, onProfileRestored }) {
  let items = $state([]);
  let next = $state(null);
  let loading = $state(false);
  let controller;

  const albumMode = $derived(
    (route.page === 'albums' && route.album === null) ||
      (route.page === 'people' && route.person !== null && route.album === null && route.view === 'albums')
  );
  const visible = $derived(
    route.page === 'media' || route.page === 'albums' || route.person !== null || route.tag !== null
  );
  const viewerItems = $derived(albumMode ? items.flatMap((item) => (item.video ? [item.video] : [])) : items);

  function pathFor(append) {
    const params = new URLSearchParams();
    if (albumMode && route.person !== null) params.set('person', route.person);
    else if (route.personFilter !== null) params.set('person', route.personFilter);
    const tag = albumMode ? null : activeTag();
    if (tag) params.set('gallery', tag.id);
    if (route.kind && !albumMode) params.set('kind', route.kind);
    if (route.query.trim()) params.set('q', route.query.trim());
    if (route.tags.length) params.set('tags', route.tags.join(','));
    if (route.sort) params.set('sort', route.sort);
    if (append && next) params.set('cursor', next);
    return (albumMode ? '/albums?' : '/media?') + params;
  }

  async function load(append, path = pathFor(append)) {
    controller?.abort();
    const current = new AbortController();
    controller = current;
    loading = true;
    setError('');
    if (!append) {
      items = [];
      next = null;
    }
    try {
      const result = await api(path, { signal: current.signal });
      if (!current.signal.aborted) {
        items = append ? [...items, ...result.items] : result.items;
        next = result.next;
      }
    } catch (cause) {
      if (!current.signal.aborted) setError(cause.message);
    } finally {
      if (!current.signal.aborted) loading = false;
    }
  }

  $effect(() => {
    if (!visible || !enabled()) return;
    const path = pathFor(false);
    onReload();
    const saved = untrack(() => {
      if (profileView.scroll === null || profileView.person !== route.person || profileView.path !== path) return null;
      const record = { items: profileView.items, next: profileView.next, scroll: profileView.scroll };
      profileView.scroll = null;
      return record;
    });
    if (saved) {
      items = [...saved.items];
      next = saved.next;
      loading = false;
      onProfileRestored?.(saved.scroll);
      return;
    }
    const timer = setTimeout(() => load(false, path), route.query ? 220 : 0);
    return () => {
      clearTimeout(timer);
      controller?.abort();
      loading = false;
    };
  });

  function rememberProfile(url, scroll) {
    profileView.person = route.person;
    profileView.url = url;
    profileView.path = pathFor(false);
    profileView.items = [...items];
    profileView.next = next;
    profileView.scroll = scroll;
  }

  return {
    get items() {
      return items;
    },
    get next() {
      return next;
    },
    get loading() {
      return loading;
    },
    get visible() {
      return visible;
    },
    get albumMode() {
      return albumMode;
    },
    get viewerItems() {
      return viewerItems;
    },
    load,
    rememberProfile
  };
}
