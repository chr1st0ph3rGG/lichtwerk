<script>
  import { Search, X } from 'lucide-svelte';
  import { text } from './i18n.js';
  import { api, session } from './api.svelte.js';
  import { route, patch } from './router.svelte.js';
  import { tagStore, remember } from './tagStore.svelte.js';
  import TagLabel from './TagLabel.svelte';
  import { tagTone } from './tagAppearance.js';

  let { open = false, setError } = $props();
  let filterSearch = $state('');
  let filterOptions = $state(null);
  const options = $derived(tagStore.options);
  const known = $derived(tagStore.known);
  const displayedOptions = $derived(filterOptions ?? options);
  const personFilter = $derived(route.personFilter === null ? null : (known[route.personFilter] ?? null));
  const filterTags = $derived(route.tags.map((id) => known[id]).filter(Boolean));

  // A new view clears the filter search and its fetched options.
  $effect(() => {
    void [route.page, route.album, route.site, route.person, route.tag, route.view];
    filterSearch = '';
  });

  $effect(() => {
    const query = filterSearch.trim();
    if (!query || session.status !== 'active') {
      filterOptions = null;
      return;
    }
    const current = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(query), { signal: current.signal })
        .then((result) => (filterOptions = result))
        .catch((cause) => {
          if (!current.signal.aborted) setError(cause.message);
        });
    }, 220);
    return () => {
      clearTimeout(timer);
      current.abort();
    };
  });

  function toggleTag(tag) {
    if (route.tags.includes(tag.id)) patch({ tags: route.tags.filter((id) => id !== tag.id) });
    else if (route.tags.length < 12) {
      remember(tag);
      patch({ tags: [...route.tags, tag.id] });
    }
  }
</script>

{#if open}
  <div class="filter-panel">
    <label class="search">
      <Search size={17} /><input
        type="search"
        placeholder={text.searchTagsPeople}
        aria-label={text.searchTagsPeople}
        bind:value={filterSearch}
      />
    </label>
    {#if route.person === null}
      <label class="person-filter">
        {text.person}
        <select
          value={personFilter?.id ?? ''}
          onchange={(event) => patch({ person: Number(event.currentTarget.value) || null })}
        >
          <option value="">{text.allPeople}</option>
          {#if personFilter && !displayedOptions.people.some((person) => person.id === personFilter.id)}
            <option value={personFilter.id}>{personFilter.name}</option>
          {/if}
          {#each displayedOptions.people as person (person.id)}<option value={person.id}>
              {person.name}
            </option>{/each}
        </select>
      </label>
    {/if}
    <div class="chips">
      {#each displayedOptions.tags as tag (tag.id)}
        <button
          class="chip"
          class:chosen={route.tags.includes(tag.id)}
          data-tag-tone={tagTone(tag.namespace)}
          aria-pressed={route.tags.includes(tag.id)}
          onclick={() => toggleTag(tag)}
        >
          <TagLabel {tag} showNamespace={false} />
        </button>
      {:else}<span class="muted">{text.noTags}</span>{/each}
    </div>
  </div>
{/if}
{#if route.tags.length || route.personFilter !== null}
  <div class="chips selected-filters">
    {#if personFilter}<button class="chip chosen" onclick={() => patch({ person: null })}>
        {personFilter.name}<X size={14} />
      </button>{/if}
    {#each filterTags as tag (tag.id)}<button
        class="chip chosen"
        data-tag-tone={tagTone(tag.namespace)}
        onclick={() => toggleTag(tag)}
      >
        <TagLabel {tag} showNamespace={false} /><X size={14} />
      </button>{/each}
  </div>
{/if}
