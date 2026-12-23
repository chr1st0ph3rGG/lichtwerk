// Shared tag cache for route headers and pickers. Lists and directories remember
// full terms here so navigation shows a header immediately; deep links resolve
// missing ids through /tags/{id}.
import { api, session } from './api.svelte.js';

const blankOptions = () => ({ people: [], albums: [], tags: [] });

export const tagStore = $state({
  known: {},
  options: blankOptions(),
  coverRevision: 0
});

export function resetTagStore() {
  tagStore.known = {};
  tagStore.options = blankOptions();
  tagStore.coverRevision = 0;
}

export function remember(...tags) {
  for (const tag of tags) {
    if (!tag) continue;
    const existing = tagStore.known[tag.id];
    // Label chips omit the term fields; keep the full term when one is known.
    if ('manual_order' in tag || !('imported' in tag) || existing) {
      tagStore.known[tag.id] = { ...existing, ...tag };
    }
  }
}

export async function refreshOptions() {
  tagStore.options = await api('/options');
  remember(...tagStore.options.people, ...tagStore.options.tags, ...tagStore.options.albums);
}

export function bumpCover() {
  tagStore.coverRevision += 1;
}

export function startTagStore(setError) {
  $effect(() => {
    if (session.status === 'active') refreshOptions().catch((cause) => setError(cause.message));
  });
}
