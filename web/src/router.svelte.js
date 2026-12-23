// History-based routing. The URL is the single source of truth for the visible
// view (page, opened album, person, site, or tag) and for the gallery filters,
// so a reload restores the view, the browser buttons work, and views can be
// shared. The Rust service answers every application path with index.html.
import { api } from './api.svelte.js';
import {
  peopleDirectory,
  resetPeopleDirectory,
  sitesDirectory,
  resetSitesDirectory,
  tagDirectory,
  resetTagDirectory
} from './directoryState.svelte.js';
import { remember } from './tagStore.svelte.js';

const pages = ['media', 'albums', 'people', 'sites', 'tags', 'import'];
const scrollByEntry = new Map();

function id(value) {
  const number = Number(value);
  return Number.isInteger(number) && number > 0 ? number : null;
}

function parse(url) {
  const segments = url.pathname.split('/').filter(Boolean);
  const [head = 'media', first] = segments;
  const page = pages.includes(head) ? head : 'media';
  const params = url.searchParams;
  const kind = params.get('kind');
  let album = null;
  let site = null;
  let person = null;
  let tag = null;
  let legacy = false;
  if (page === 'albums') {
    album = id(first);
  } else if (page === 'people') {
    person = id(first);
    if (segments[2] === 'albums') {
      album = id(segments[3]);
      legacy = person !== null && album !== null;
    }
  } else if (page === 'sites') {
    site = id(first);
    if (segments[2] === 'albums') album = id(segments[3]);
  } else if (page === 'tags') {
    tag = id(first);
  }
  return {
    page,
    album,
    site,
    person,
    tag,
    legacy,
    view: params.get('view') === 'media' ? 'media' : 'albums',
    kind: kind === 'image' || kind === 'video' ? kind : '',
    query: params.get('q') ?? '',
    tags: (params.get('tags') ?? '').split(',').map(id).filter(Boolean),
    personFilter: params.has('person') ? id(params.get('person')) : null,
    sort: params.get('sort') ?? ''
  };
}

let entrySequence = 0;
function makeEntry() {
  entrySequence += 1;
  return globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}-${entrySequence.toString(36)}`;
}

function currentState() {
  return history.state && typeof history.state === 'object' ? history.state : {};
}

let currentEntry = currentState().entryId ?? null;
if (!currentEntry) {
  currentEntry = makeEntry();
  history.replaceState({ ...currentState(), entryId: currentEntry }, '', location.href);
}
if ('scrollRestoration' in history) history.scrollRestoration = 'manual';

export const historyNavigation = $state({
  entry: currentEntry,
  action: 'initial',
  pendingScroll: null,
  sequence: 0
});

export const route = $state({ ...parse(new URL(location.href)), entry: currentEntry });

function sync() {
  Object.assign(route, { ...parse(new URL(location.href)), entry: currentEntry });
}

function recordScroll() {
  if (currentEntry) scrollByEntry.set(currentEntry, window.scrollY);
}

window.addEventListener(
  'scroll',
  () => {
    recordScroll();
  },
  { passive: true }
);

function onPopState() {
  let state = currentState();
  if (!state.entryId) {
    state = { ...state, entryId: makeEntry() };
    history.replaceState(state, '', location.href);
  }
  currentEntry = state.entryId;
  const target = scrollByEntry.has(currentEntry)
    ? scrollByEntry.get(currentEntry)
    : typeof state.scroll === 'number'
      ? state.scroll
      : 0;
  historyNavigation.entry = currentEntry;
  historyNavigation.action = 'pop';
  historyNavigation.pendingScroll = target;
  historyNavigation.sequence += 1;
  navigationIntent += 1;
  sync();
}

window.addEventListener('popstate', onPopState);

// Builds the path of a page and its opened entity. A site-scoped album nests
// below the site: /sites/7/albums/3. Standalone albums use /albums/3.
export function pagePath({ page, id: entity = null, album = null }) {
  let path = '/' + page;
  if (entity !== null) path += '/' + entity;
  if (album !== null) path += '/albums/' + album;
  return path;
}

export function albumPath(album, contextSite = null) {
  const siteIds = Array.isArray(album.site_ids) ? album.site_ids : null;
  if (contextSite !== null && (siteIds === null || siteIds.includes(contextSite))) {
    return pagePath({ page: 'sites', id: contextSite, album: album.id });
  }
  if (Number.isInteger(album.site_id)) {
    return pagePath({ page: 'sites', id: album.site_id, album: album.id });
  }
  if (siteIds?.length === 1) return pagePath({ page: 'sites', id: siteIds[0], album: album.id });
  return pagePath({ page: 'albums', id: album.id });
}

let navigationIntent = 0;

export function navigate(path, { replace = false, preserveEntry = false } = {}) {
  const currentPath = location.pathname + location.search;
  if (path === currentPath && (!replace || preserveEntry)) {
    sync();
    return;
  }
  navigationIntent += 1;
  let state = currentState();
  if (replace) {
    const entry = preserveEntry && state.entryId ? state.entryId : makeEntry();
    if (preserveEntry) scrollByEntry.set(entry, window.scrollY);
    history.replaceState({ ...(preserveEntry ? state : {}), entryId: entry }, '', path);
    currentEntry = entry;
    historyNavigation.entry = entry;
    historyNavigation.action = 'replace';
    historyNavigation.pendingScroll = null;
    historyNavigation.sequence += 1;
  } else {
    recordScroll();
    history.replaceState({ ...state, entryId: currentEntry, scroll: window.scrollY }, '', location.href);
    const entry = makeEntry();
    history.pushState({ entryId: entry }, '', path);
    currentEntry = entry;
    historyNavigation.entry = entry;
    historyNavigation.action = 'push';
    historyNavigation.pendingScroll = null;
    historyNavigation.sequence += 1;
  }
  sync();
}

// Changes query parameters on the current entry. Filter changes replace the
// entry instead of pushing one, so the back button steps through views rather
// than through every keystroke. Empty values remove the parameter.
export function patch(changes) {
  const params = new URLSearchParams(location.search);
  for (const [key, value] of Object.entries(changes)) {
    const values = Array.isArray(value) ? value : null;
    if (value == null || value === '' || (values && !value.length)) params.delete(key);
    else params.set(key, values ? value.join(',') : value);
  }
  const query = params.toString();
  const target = location.pathname + (query ? '?' + query : '');
  if (target !== location.pathname + location.search) {
    navigate(target, { replace: true, preserveEntry: true });
  }
}

export function restoreScrollForEntry(entry, fallback = null) {
  if (entry !== historyNavigation.entry) return false;
  const target = historyNavigation.pendingScroll ?? fallback;
  if (target === null) return false;
  historyNavigation.pendingScroll = null;
  scrollByEntry.set(entry, target);
  window.scrollTo(0, target);
  return true;
}

function go(path, tag) {
  if (tag) remember(tag);
  navigate(path);
  window.scrollTo(0, 0);
  scrollByEntry.set(historyNavigation.entry, 0);
}

function captureDirectoryScroll() {
  if (route.page === 'people' && route.person === null && route.album === null) {
    peopleDirectory.scroll = window.scrollY;
  } else if (route.page === 'sites' && route.site === null && route.album === null) {
    sitesDirectory.scroll = window.scrollY;
  } else if (route.page === 'tags' && route.tag === null) {
    tagDirectory.scroll = window.scrollY;
  }
}

export function openPage(destination) {
  captureDirectoryScroll();
  if (destination === 'people' && route.page !== 'people') resetPeopleDirectory();
  if (destination === 'sites' && route.page !== 'sites') resetSitesDirectory();
  if (destination === 'tags' && route.page !== 'tags') resetTagDirectory();
  go('/' + destination);
}

export function openProfile(person) {
  remember(person);
  captureDirectoryScroll();
  go(pagePath({ page: 'people', id: person.id }));
}

export function openSite(site) {
  remember(site);
  captureDirectoryScroll();
  go(pagePath({ page: 'sites', id: site.id }));
}

export async function openAlbum(item, contextSite = null) {
  if (!item || item.id == null) return;
  const token = ++navigationIntent;
  captureDirectoryScroll();
  remember(item);
  let path;
  if (contextSite !== null || Number.isInteger(item.site_id) || Array.isArray(item.site_ids)) {
    path = albumPath(item, contextSite);
  } else {
    let album = item;
    try {
      const detail = await api('/albums/' + item.id);
      if (token !== navigationIntent) return;
      remember(detail);
      album = detail;
      path = albumPath(detail);
    } catch {
      if (token !== navigationIntent) return;
      path = pagePath({ page: 'albums', id: item.id });
    }
    if (token !== navigationIntent) return;
    remember(album);
  }
  if (token !== navigationIntent) return;
  go(path);
}

export function openTags(tag) {
  remember(tag);
  captureDirectoryScroll();
  go(pagePath({ page: 'tags', id: tag.id }));
}

export async function openDirectoryTag(tag) {
  if (tag.namespace === 'site') openSite(tag);
  else if (tag.namespace === 'person') openProfile(tag);
  else if (tag.namespace === 'album') await openAlbum(tag, Number.isInteger(tag.site_id) ? tag.site_id : null);
  else openTags(tag);
}
