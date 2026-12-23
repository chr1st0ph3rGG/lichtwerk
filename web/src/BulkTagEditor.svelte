<script>
  import { onMount } from 'svelte';
  import { Search, X } from 'lucide-svelte';
  import { countLabel, text } from './i18n.js';
  import { api } from './api.svelte.js';
  import { tagStore } from './tagStore.svelte.js';
  import TagLabel from './TagLabel.svelte';
  import { tagTone } from './tagAppearance.js';

  let { ids, onclose, onapplied } = $props();
  let dialog = $state();
  let search = $state('');
  let matches = $state(null);
  let picked = $state([]);
  let newTag = $state('');
  let busy = $state(false);
  let error = $state('');

  const shown = $derived(matches ?? tagStore.options);
  const candidates = $derived([...shown.tags, ...shown.people, ...shown.albums]);
  const count = $derived(countLabel(text.selectionCount, ids.length));

  onMount(() => dialog.showModal());

  $effect(() => {
    const query = search.trim();
    matches = null;
    if (!query) return;
    const request = new AbortController();
    const timer = setTimeout(() => {
      api('/options?q=' + encodeURIComponent(query), { signal: request.signal })
        .then((result) => (matches = result))
        .catch((cause) => {
          if (!request.signal.aborted) error = cause.message;
        });
    }, 200);
    return () => {
      clearTimeout(timer);
      request.abort();
    };
  });

  function toggle(tag) {
    picked = picked.some((entry) => entry.id === tag.id)
      ? picked.filter((entry) => entry.id !== tag.id)
      : [...picked, tag];
  }

  async function apply(remove) {
    if (busy) return;
    busy = true;
    error = '';
    try {
      const result = await api('/media/labels', {
        body: {
          media_ids: ids,
          tag_ids: picked.map((tag) => tag.id),
          new_tag: remove ? null : newTag.trim() || null,
          remove
        }
      });
      onapplied(result.changed);
      dialog?.close();
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
    }
  }
</script>

<dialog
  class="bulk-tag-dialog"
  bind:this={dialog}
  {onclose}
  oncancel={(event) => {
    if (busy) event.preventDefault();
  }}
  aria-labelledby="bulk-tag-title"
>
  <div class="bulk-tag-panel">
    <div class="dialog-heading">
      <h2 id="bulk-tag-title">{text.tagSelection}</h2>
      <button class="icon-button" disabled={busy} aria-label={text.close} onclick={() => dialog.close()}>
        <X size={20} />
      </button>
    </div>
    <p>{count}</p>
    <form
      class="bulk-tag-form"
      onsubmit={(event) => {
        event.preventDefault();
        apply(false);
      }}
    >
      <label class="search">
        <Search size={18} />
        <input
          type="search"
          aria-label={text.findBulkTags}
          placeholder={text.findBulkTags}
          bind:value={search}
          disabled={busy}
        />
      </label>
      {#if picked.length}
        <div class="chips">
          {#each picked as tag (tag.id)}
            <button
              type="button"
              class="chip chosen"
              data-tag-tone={tagTone(tag.namespace)}
              onclick={() => toggle(tag)}
              disabled={busy}
            >
              <TagLabel {tag} /><X size={14} />
            </button>
          {/each}
        </div>
      {/if}
      <div class="bulk-tag-options" role="group" aria-label={text.chooseExistingTag}>
        {#each candidates as tag (tag.id)}
          <label>
            <input
              type="checkbox"
              checked={picked.some((entry) => entry.id === tag.id)}
              onchange={() => toggle(tag)}
              disabled={busy}
            />
            <span>
              <TagLabel {tag} />{#if tag.source_path}<small>{tag.source_path}</small>{/if}
            </span>
          </label>
        {:else}
          <p class="muted">{text.noTags}</p>
        {/each}
      </div>
      <label class="bulk-tag-new">
        <span>{text.newBulkTag}</span>
        <input maxlength="154" placeholder={text.tagName} bind:value={newTag} disabled={busy} />
      </label>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="cover-actions">
        <button
          type="button"
          class="secondary"
          onclick={() => apply(true)}
          disabled={busy || !picked.length || !!newTag.trim()}
        >
          {text.removeBulkTags}
        </button>
        <button class="primary" disabled={busy || (!picked.length && !newTag.trim())}>
          {busy ? text.applyingTags : text.addBulkTags}
        </button>
      </div>
    </form>
  </div>
</dialog>
