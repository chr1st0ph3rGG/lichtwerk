// History-based routing. The URL is the single source of truth for the visible
// view (page, opened album, person, or tag) and for the gallery filters, so a
// reload restores the view, the browser buttons work, and views can be shared.
// The Rust service answers every application path with index.html.
import { profileView, resetProfileView } from './profileView.svelte.js';
import { peopleDirectory, resetPeopleDirectory } from './peopleDirectory.svelte.js';
import { remember } from './tagStore.svelte.js';

const pages = ['media', 'albums', 'people', 'tags', 'import'];

function id(value) {
  const number = Number(value);
  return Number.isInteger(number) && number > 0 ? number : null;
}

function parse(url) {
  const [head = 'media', first, third, fourth] = url.pathname.split('/').filter(Boolean);
  const page = pages.includes(head) ? head : 'media';
  const params = url.searchParams;
  const kind = params.get('kind');
  return {
    page,
    album: page === 'albums' ? id(first) : page === 'people' && third === 'albums' ? id(fourth) : null,
    person: page === 'people' ? id(first) : null,
    tag: page === 'tags' ? id(first) : null,
    view: params.get('view') === 'media' ? 'media' : 'albums',
    kind: kind === 'image' || kind === 'video' ? kind : '',
    query: params.get('q') ?? '',
    tags: (params.get('tags') ?? '').split(',').map(id).filter(Boolean),
    personFilter: params.has('person') ? id(params.get('person')) : null,
    sort: params.get('sort') ?? ''
  };
}

export const route = $state(parse(new URL(location.href)));

function sync() {
  Object.assign(route, parse(new URL(location.href)));
}

window.addEventListener('popstate', sync);

// Builds the path of a page and its opened entity. An album inside a person
// nests below the person: /people/7/albums/3.
export function pagePath({ page, id: entity = null, album = null }) {
  let path = '/' + page;
  if (entity !== null) path += '/' + entity;
  if (album !== null) path += '/albums/' + album;
  return path;
}

export function navigate(path, { replace = false } = {}) {
  if (path !== location.pathname + location.search) {
    history[replace ? 'replaceState' : 'pushState'](null, '', path);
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
  navigate(location.pathname + (query ? '?' + query : ''), { replace: true });
}

function go(path, tag) {
  if (tag) remember(tag);
  navigate(path);
  window.scrollTo(0, 0);
}

export function goToParent() {
  if (route.album !== null) {
    const returnUrl = route.person !== null && profileView.person === route.person ? profileView.url : '';
    go(returnUrl || (route.person !== null ? pagePath({ page: 'people', id: route.person }) : '/albums'));
  } else if (route.tag !== null) go('/tags');
  else if (route.person !== null) go('/people');
  else window.scrollTo(0, 0);
}

export function openPage(destination) {
  // Returning to All people from a profile keeps the saved directory state;
  // every other page navigation starts the people directory fresh.
  if (!(route.page === 'people' && destination === 'people')) resetPeopleDirectory();
  resetProfileView();
  go('/' + destination);
}

export function openProfile(person) {
  remember(person);
  resetProfileView();
  if (route.page === 'people' && route.person === null) peopleDirectory.scroll = window.scrollY;
  else resetPeopleDirectory();
  go(pagePath({ page: 'people', id: person.id }));
}

export function openAlbum(item, rememberProfile = null) {
  remember(item);
  if (route.page === 'people' && route.person !== null && route.album === null) {
    rememberProfile?.(location.pathname + location.search, window.scrollY);
  } else resetProfileView();
  go(
    route.page === 'albums'
      ? pagePath({ page: 'albums', id: item.id })
      : pagePath({ page: 'people', id: route.person, album: item.id })
  );
}

export function openTags(tag) {
  remember(tag);
  resetProfileView();
  go(pagePath({ page: 'tags', id: tag.id }));
}

export function openDirectoryTag(tag) {
  if (tag.namespace === 'person') openProfile(tag);
  else if (tag.namespace === 'album') {
    remember(tag);
    resetProfileView();
    go(pagePath({ page: 'albums', id: tag.id }));
  } else openTags(tag);
}
