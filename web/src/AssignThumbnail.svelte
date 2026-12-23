<script>
  import { onMount } from 'svelte';
  import { X } from 'lucide-svelte';
  import CoverEditor from './CoverEditor.svelte';
  import TagOptionList from './TagOptionList.svelte';
  import { text } from './i18n.js';
  import { api } from './api.svelte.js';

  let { asset, onclose, onsaved, site = null } = $props();
  let dialog;
  let tags = $state(null);
  let tagId = $state(null);
  let error = $state('');

  onMount(() => {
    dialog.showModal();
    const request = new AbortController();
    api('/asset/' + asset.id + '/label', { signal: request.signal })
      .then(({ inferred_person, people, tags: assigned }) => {
        const labels = [inferred_person, ...people, ...assigned].filter(Boolean);
        tags = [...new Map(labels.map((tag) => [tag.id, tag])).values()];
      })
      .catch((cause) => {
        if (!request.signal.aborted) error = cause.message;
      });
    return () => request.abort();
  });

  async function save(id) {
    await onsaved(id);
    dialog.close();
  }
</script>

<dialog class="thumbnail-dialog" bind:this={dialog} {onclose} aria-labelledby="thumbnail-title">
  <div class="dialog-panel">
    <div class="dialog-heading">
      <h2 id="thumbnail-title">{text.assignThumbnail}</h2>
      <button class="icon-button" aria-label={text.close} onclick={() => dialog.close()}><X size={20} /></button>
    </div>
    {#if error}
      <p class="error" role="alert">{error}</p>
    {:else if !tags}
      <p role="status">{text.loading}</p>
    {:else if !tags.length}
      <p>{text.noAssignedTags}</p>
    {:else}
      <section class="tag-cover-editor">
        <label class="cover-upload">
          {text.assignedTag}
          <select bind:value={tagId}>
            <option value={null}>{text.chooseAssignedTag}</option>
            <TagOptionList {tags} />
          </select>
        </label>
        <CoverEditor
          {asset}
          {tagId}
          onsaved={save}
          site={tags?.find((tag) => tag.id === tagId)?.namespace === 'album' ? site : null}
        />
      </section>
    {/if}
  </div>
</dialog>
