<script>
  import { tick } from 'svelte';
  import { text, format } from './i18n.js';
  import { api } from './api.svelte.js';
  import { openDirectoryTag } from './router.svelte.js';
  import { tagStore, refreshOptions } from './tagStore.svelte.js';
  import TagLabel from './TagLabel.svelte';
  import { tagNamespaces, tagTone } from './tagAppearance.js';
  import { splitTagInput, suggestTags, validNamespace, validTagInput } from './tagInput.js';
  import { Plus, X } from 'lucide-svelte';
  let { target, id } = $props();
  const PAGE_SIZE = 30;
  let labels = $state(null);
  let tag = $state('');
  let busy = $state(false);
  let error = $state('');
  let adding = $state(false);
  let inputFocused = $state(false);
  let activeIndex = $state(-1);
  let tagInput = $state();
  let addButton = $state();
  let remote = $state({ key: '', tags: [], next: null, loading: false });
  let remoteGeneration = 0;
  let remoteTimer;
  let remoteController;

  const cloud = $derived.by(() => {
    if (!labels) return [];
    const entries = [];
    if (labels.inferred_person) {
      entries.push({ ...labels.inferred_person, key: 'inferred-' + labels.inferred_person.id, inferred: true });
    }
    for (const entry of labels.people) {
      entries.push({ ...entry, key: 'person-' + entry.id, inferred: false, imported: false });
    }
    for (const entry of labels.tags) {
      entries.push({ ...entry, key: 'tag-' + entry.id, inferred: false });
    }
    return entries;
  });
  const assignedIds = $derived(new Set(cloud.map((entry) => entry.id)));
  const knownTags = $derived.by(() => {
    const known = new Map();
    const { people, tags, albums } = tagStore.options;
    for (const entry of [...cloud, ...people, ...tags, ...albums]) {
      if (entry && !known.has(entry.id)) known.set(entry.id, entry);
    }
    return [...known.values()];
  });
  const namespaces = $derived(
    [...new Set([...Object.keys(tagNamespaces), ...knownTags.map((entry) => entry.namespace).filter(Boolean)])].sort(
      (left, right) => left.localeCompare(right)
    )
  );
  const remoteKey = $derived.by(() => {
    const { namespaced, namespace, name } = splitTagInput(tag);
    if (namespaced) {
      return validNamespace(namespace) ? 'ns:' + namespace.toLowerCase() + ':' + name.toLowerCase() : '';
    }
    const needle = tag.trim().toLowerCase();
    return needle ? 'general:' + needle : '';
  });
  const remoteTags = $derived(remote.key !== '' && remote.key === remoteKey ? remote.tags : null);
  const suggestions = $derived(suggestTags(tag, knownTags, namespaces, assignedIds, remoteTags));
  const options = $derived([
    ...suggestions.namespaces.map((namespace) => ({ kind: 'namespace', id: 'namespace-' + namespace, namespace })),
    ...suggestions.tags.map((entry) => ({ kind: 'tag', id: 'tag-' + entry.id, tag: entry })),
    ...(suggestions.create ? [{ kind: 'create', id: 'create', value: suggestions.create }] : [])
  ]);
  const showSuggestions = $derived(adding && inputFocused && (options.length > 0 || remote.loading));
  const activeId = $derived(
    activeIndex >= 0 && options[activeIndex] ? 'tag-option-' + options[activeIndex].id : undefined
  );

  $effect(() => {
    const controller = new AbortController();
    api(`/${target}/${id}/label`, { signal: controller.signal })
      .then((result) => (labels = result))
      .catch((cause) => {
        if (!controller.signal.aborted) error = cause.message;
      });
    return () => controller.abort();
  });

  $effect(() => {
    if (adding) tick().then(() => tagInput?.focus());
  });

  $effect(() => {
    tag;
    activeIndex = -1;
  });

  $effect(() => {
    if (!adding) {
      remoteGeneration += 1;
      clearTimeout(remoteTimer);
      remoteController?.abort();
      remote = { key: '', tags: [], next: null, loading: false };
      return;
    }
    const { namespaced, namespace, name } = splitTagInput(tag);
    const key = remoteKey;
    const generation = ++remoteGeneration;
    clearTimeout(remoteTimer);
    remoteController?.abort();
    if (!key) {
      remote = { key: '', tags: [], next: null, loading: false };
      return;
    }
    const targetNamespace = namespaced ? namespace.toLowerCase() : '';
    const delay = name.trim() ? 150 : 0;
    remote = { key: '', tags: [], next: null, loading: true };
    remoteTimer = setTimeout(() => {
      const controller = new AbortController();
      remoteController = controller;
      fetchTagPage(targetNamespace, name, null, controller.signal)
        .then((result) => {
          if (generation !== remoteGeneration || controller.signal.aborted) return;
          remote = { key, tags: result.items, next: result.next, loading: false };
        })
        .catch((cause) => {
          if (generation !== remoteGeneration || controller.signal.aborted) return;
          remote = { key, tags: [], next: null, loading: false };
          error = cause.message;
        });
    }, delay);
    return () => {
      clearTimeout(remoteTimer);
      remoteController?.abort();
    };
  });

  async function fetchTagPage(namespace, query, cursor, signal) {
    const params = new URLSearchParams();
    params.set('namespace', namespace);
    const needle = query.trim();
    if (needle) params.set('q', needle);
    params.set('limit', String(PAGE_SIZE));
    if (cursor) params.set('cursor', cursor);
    return api('/tags?' + params, { signal });
  }

  async function loadMore() {
    if (remote.loading || !remote.next || remote.key === '' || remote.key !== remoteKey) return;
    const generation = remoteGeneration;
    const key = remote.key;
    const { namespaced, namespace, name } = splitTagInput(tag);
    const targetNamespace = namespaced ? namespace.toLowerCase() : '';
    const controller = new AbortController();
    remoteController = controller;
    const previous = remote;
    remote = { ...remote, loading: true };
    try {
      const result = await fetchTagPage(targetNamespace, name, previous.next, controller.signal);
      if (generation !== remoteGeneration || controller.signal.aborted) return;
      const seen = new Set(previous.tags.map((entry) => entry.id));
      remote = {
        key,
        tags: [...previous.tags, ...result.items.filter((entry) => !seen.has(entry.id))],
        next: result.next,
        loading: false
      };
    } catch (cause) {
      if (generation !== remoteGeneration || controller.signal.aborted) return;
      remote = { ...previous, loading: false };
      error = cause.message;
    }
  }

  function suggestionsScroll(event) {
    const list = event.currentTarget;
    if (list.scrollHeight - list.scrollTop - list.clientHeight < 24) loadMore();
  }

  async function save(change) {
    if (busy) return false;
    busy = true;
    error = '';
    try {
      labels = await api(`/${target}/${id}/label`, { body: change });
      await refreshOptions();
      return true;
    } catch (cause) {
      error = cause.message;
      return false;
    } finally {
      busy = false;
    }
  }

  function remove(entry) {
    return save(
      entry.namespace === 'person' ? { person_id: entry.id, remove: true } : { tag_id: entry.id, remove: true }
    );
  }

  async function closeAdding() {
    adding = false;
    tag = '';
    activeIndex = -1;
    inputFocused = false;
    await tick();
    addButton?.focus();
  }

  function toggleAdding() {
    if (adding) closeAdding();
    else {
      error = '';
      adding = true;
    }
  }

  async function focusTagInput(end = false) {
    await tick();
    tagInput?.focus();
    if (end) tagInput?.setSelectionRange(tag.length, tag.length);
  }

  async function submitValue() {
    const value = tag.trim();
    if (!value || busy) return;
    if (!value.includes('::')) {
      const match = suggestions.namespaces.find((entry) => entry.toLowerCase() === value.toLowerCase());
      if (match) {
        tag = match + '::';
        await focusTagInput(true);
        return;
      }
    }
    if (!validTagInput(value)) return;
    if (await save({ tag: value })) await closeAdding();
  }

  async function submit(event) {
    event.preventDefault();
    await submitValue();
  }

  async function addExisting(entry) {
    if (await save({ tag_id: entry.id })) await closeAdding();
  }

  async function choose(option) {
    if (option.kind === 'namespace') {
      tag = option.namespace + '::';
      activeIndex = -1;
      await focusTagInput(true);
    } else if (option.kind === 'tag') {
      await addExisting(option.tag);
    } else {
      if (await save({ tag: option.value })) await closeAdding();
    }
  }

  function keydown(event) {
    if (event.key === 'ArrowDown') {
      if (!options.length) return;
      event.preventDefault();
      if (activeIndex >= options.length - 1) {
        if (remote.next) loadMore();
        if (remote.next) return;
      }
      activeIndex = (activeIndex + 1) % options.length;
    } else if (event.key === 'ArrowUp') {
      if (!options.length) return;
      event.preventDefault();
      activeIndex = activeIndex <= 0 ? options.length - 1 : activeIndex - 1;
    } else if (event.key === 'Enter') {
      event.preventDefault();
      if (activeIndex >= 0 && options[activeIndex]) choose(options[activeIndex]);
      else submitValue();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      closeAdding();
    }
  }
</script>

{#if labels}
  <section class="label-section">
    <h3>{text.tags}</h3>
    <div class="chips">
      {#each cloud as entry (entry.key)}
        <span
          class="chip"
          data-tag-tone={tagTone(entry.namespace)}
          title={entry.imported ? text.importFolder : entry.inferred ? text.importedPerson : undefined}
        >
          <button class="chip-link" onclick={() => openDirectoryTag(entry)}><TagLabel tag={entry} /></button>
          {#if !entry.inferred && (target === 'asset' || !entry.imported)}
            <button
              disabled={busy}
              aria-label={format(entry.namespace === 'person' ? text.removePerson : text.removeTag, {
                name: entry.name
              })}
              onclick={() => remove(entry)}
            >
              <X size={13} />
            </button>
          {/if}
        </span>
      {/each}
      <button
        class="chip chip-add"
        bind:this={addButton}
        aria-label={text.addTag}
        aria-expanded={adding}
        disabled={busy}
        onclick={toggleAdding}
      >
        <Plus size={15} />
      </button>
    </div>
    {#if adding}
      <form class="editor-row tag-add" onsubmit={submit}>
        <div class="tag-autocomplete">
          <input
            maxlength="154"
            role="combobox"
            autocomplete="off"
            spellcheck="false"
            aria-label={text.addTag}
            placeholder={text.addTag}
            aria-autocomplete="list"
            aria-expanded={showSuggestions}
            aria-controls={showSuggestions ? 'tag-suggestions' : undefined}
            aria-activedescendant={showSuggestions ? activeId : undefined}
            bind:value={tag}
            bind:this={tagInput}
            onkeydown={keydown}
            onfocus={() => (inputFocused = true)}
            onblur={() => (inputFocused = false)}
          />
          {#if showSuggestions}
            <ul
              id="tag-suggestions"
              class="tag-suggestions"
              role="listbox"
              aria-label={text.tagSuggestions}
              onscroll={suggestionsScroll}
            >
              {#each options as option, index (option.id)}
                <li
                  id={'tag-option-' + option.id}
                  role="option"
                  aria-selected={activeIndex === index}
                  onmousedown={(event) => event.preventDefault()}
                  onclick={() => choose(option)}
                  onkeydown={(event) => {
                    if (event.key === 'Enter' || event.key === ' ') {
                      event.preventDefault();
                      choose(option);
                    }
                  }}
                >
                  {#if option.kind === 'namespace'}
                    <span>{option.namespace}::</span>
                  {:else if option.kind === 'tag'}
                    <TagLabel tag={option.tag} />
                    {#if option.tag.source_path}<small>{option.tag.source_path}</small>{/if}
                  {:else}
                    <span>{format(text.createTagOption, { name: option.value })}</span>
                  {/if}
                </li>
              {/each}
              {#if remote.loading}
                <li class="tag-suggestions-status" role="presentation">{text.loading}</li>
              {/if}
            </ul>
          {/if}
        </div>
        <button class="icon-button" disabled={busy || !validTagInput(tag)} aria-label={text.saveTag}>
          <Plus size={18} />
        </button>
      </form>
    {/if}
  </section>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
