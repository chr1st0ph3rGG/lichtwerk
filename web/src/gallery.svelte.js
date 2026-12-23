import { untrack } from 'svelte';
import { api } from './api.svelte.js';
import { route } from './router.svelte.js';

export function createGallery({ enabled, activeTag, onReload, setError }) {
  let items = $state([]);
  let next = $state(null);
  let loading = $state(false);
  let controller;
  const cache = new Map();
  let active = null;

  const siteAlbums = $derived(route.page === 'sites' && route.site !== null && route.album === null);
  const siteAlbum = $derived(route.page === 'sites' && route.site !== null && route.album !== null);
  const albumMode = $derived(
    (route.page === 'albums' && route.album === null) ||
      (route.page === 'people' && route.person !== null && route.album === null && route.view === 'albums') ||
      siteAlbums
  );
  const visible = $derived(
    route.page === 'media' ||
      route.page === 'albums' ||
      route.person !== null ||
      (route.page === 'sites' && route.site !== null) ||
      route.tag !== null
  );
  const viewerItems = $derived(albumMode ? items.flatMap((item) => (item.video ? [item.video] : [])) : items);

  function pathFor(append) {
    const params = new URLSearchParams();
    if (siteAlbum) {
      params.set('gallery', route.album);
      params.set('site', route.site);
      if (route.personFilter !== null) params.set('person', route.personFilter);
      if (route.kind) params.set('kind', route.kind);
      if (route.query.trim()) params.set('q', route.query.trim());
      if (route.tags.length) params.set('tags', route.tags.join(','));
      if (route.sort) params.set('sort', route.sort);
      if (append && next) params.set('cursor', next);
      return '/media?' + params;
    }
    if (siteAlbums) {
      if (route.personFilter !== null) params.set('person', route.personFilter);
      if (route.query.trim()) params.set('q', route.query.trim());
      if (route.tags.length) params.set('tags', route.tags.join(','));
      if (route.sort) params.set('sort', route.sort);
      if (append && next) params.set('cursor', next);
      return `/sites/${route.site}/albums?` + params;
    }
    if (albumMode) {
      if (route.person !== null) params.set('person', route.person);
      else if (route.personFilter !== null) params.set('person', route.personFilter);
    } else if (route.personFilter !== null) params.set('person', route.personFilter);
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
    const entry = route.entry;
    const path = pathFor(false);
    const visibleNow = visible;
    const enabledNow = enabled();
    if (active && (active.entry !== entry || active.path !== path)) {
      const saved = untrack(() => ({ items: [...items], next }));
      cache.set(active.entry, { path: active.path, ...saved });
    }
    if (!visibleNow || !enabledNow) {
      controller?.abort();
      loading = false;
      return;
    }
    const cached = cache.get(entry);
    if (cached && cached.path === path) {
      onReload();
      controller?.abort();
      items = [...cached.items];
      next = cached.next;
      loading = false;
      active = { entry, path };
      return;
    }
    active = { entry, path };
    onReload();
    items = [];
    next = null;
    loading = true;
    const timer = setTimeout(() => load(false, path), route.query ? 220 : 0);
    return () => {
      clearTimeout(timer);
      controller?.abort();
      loading = false;
    };
  });

  function clearCache() {
    cache.clear();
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
    clearCache
  };
}
