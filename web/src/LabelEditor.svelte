<script>
  import { tick } from 'svelte';
  import { text, format } from './i18n.js';
  import { api } from './api.svelte.js';
  import TagLabel from './TagLabel.svelte';
  import { tagNamespaces, tagTone } from './tagAppearance.js';
  import { suggestTags, validTagInput } from './tagInput.js';
  import { Plus, X } from 'lucide-svelte';
  let { target, id, people, allTags, onupdate, onopen } = $props();
  let labels = $state(null);
  let tag = $state('');
  let busy = $state(false);
  let error = $state('');
  let adding = $state(false);
  let activeIndex = $state(-1);
  let tagInput = $state();
  let addButton = $state();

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
  const assignedIds = $derived(new Set(cloud.map(entry => entry.id)));
  const knownTags = $derived.by(() => {
    const known = new Map();
    for (const entry of [...cloud, ...(people ?? []), ...(allTags ?? [])]) {
      if (entry && !known.has(entry.id)) known.set(entry.id, entry);
    }
    return [...known.values()];
  });
  const namespaces = $derived([...new Set([
    ...Object.keys(tagNamespaces),
    ...knownTags.map(entry => entry.namespace).filter(Boolean),
  ])].sort((left, right) => left.localeCompare(right)));
  const suggestions = $derived(suggestTags(tag, knownTags, namespaces, assignedIds));
  const options = $derived([
    ...suggestions.namespaces.map(namespace => ({ kind: 'namespace', id: 'namespace-' + namespace, namespace })),
    ...suggestions.tags.map(entry => ({ kind: 'tag', id: 'tag-' + entry.id, tag: entry })),
    ...(suggestions.create ? [{ kind: 'create', id: 'create', value: suggestions.create }] : []),
  ]);
  const activeId = $derived(activeIndex >= 0 && options[activeIndex]
    ? 'tag-option-' + options[activeIndex].id : undefined);

  $effect(() => {
    const controller = new AbortController();
    api(`/${target}/${id}/label`, { signal: controller.signal })
      .then(result => labels = result)
      .catch(cause => { if (!controller.signal.aborted) error = cause.message; });
    return () => controller.abort();
  });

  $effect(() => {
    if (adding) tick().then(() => tagInput?.focus());
  });

  $effect(() => {
    tag;
    activeIndex = -1;
  });

  async function save(change) {
    if (busy) return false;
    busy = true;
    error = '';
    try {
      labels = await api(`/${target}/${id}/label`, { body: change });
      await onupdate();
      return true;
    } catch (cause) {
      error = cause.message;
      return false;
    } finally { busy = false; }
  }

  function remove(entry) {
    return save(entry.namespace === 'person'
      ? { person_id: entry.id, remove: true }
      : { tag_id: entry.id, remove: true });
  }

  async function closeAdding() {
    adding = false;
    tag = '';
    activeIndex = -1;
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
      const match = suggestions.namespaces.find(entry => entry.toLowerCase() === value.toLowerCase());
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
        <span class="chip" data-tag-tone={tagTone(entry.namespace)}
          title={entry.imported ? text.importFolder : entry.inferred ? text.importedPerson : undefined}>
          <button class="chip-link" onclick={() => onopen?.(entry)}><TagLabel tag={entry} /></button>
          {#if !entry.imported && !entry.inferred}
            <button disabled={busy}
              aria-label={format(entry.namespace === 'person' ? text.removePerson : text.removeTag, { name: entry.name })}
              onclick={() => remove(entry)}><X size={13} /></button>
          {/if}
        </span>
      {/each}
      <button class="chip chip-add" bind:this={addButton} aria-label={text.addTag}
        aria-expanded={adding} disabled={busy} onclick={toggleAdding}><Plus size={15} /></button>
    </div>
    {#if adding}
      <form class="editor-row tag-add" onsubmit={submit}>
        <div class="tag-autocomplete">
          <input maxlength="154" role="combobox" autocomplete="off" spellcheck="false"
            aria-label={text.addTag} placeholder={text.addTag} aria-autocomplete="list"
            aria-expanded={options.length > 0} aria-controls={options.length ? 'tag-suggestions' : undefined}
            aria-activedescendant={activeId} bind:value={tag} bind:this={tagInput} onkeydown={keydown} />
          {#if options.length}
            <ul id="tag-suggestions" class="tag-suggestions" role="listbox" aria-label={text.tagSuggestions}>
              {#each options as option, index (option.id)}
                <li id={'tag-option-' + option.id} role="option" aria-selected={activeIndex === index}
                  onmousedown={event => event.preventDefault()} onclick={() => choose(option)}
                  onkeydown={event => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); choose(option); } }}>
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
            </ul>
          {/if}
        </div>
        <button class="icon-button" disabled={busy || !validTagInput(tag)} aria-label={text.saveTag}><Plus size={18} /></button>
      </form>
    {/if}
  </section>
{/if}
{#if error}<p class="error" role="alert">{error}</p>{/if}
