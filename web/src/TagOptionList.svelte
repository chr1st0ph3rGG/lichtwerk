<script>
  import { text } from './i18n.js';
  import { tagNamespaceLabel, tagOptionGroups } from './tagAppearance.js';

  let { tags, showSource = false } = $props();
  const groups = $derived(tagOptionGroups(tags));
</script>

{#each groups as group (group.key)}
  {#if group.labelKey}
    <optgroup label={tagNamespaceLabel(group.key, text)}>
      {#each group.tags as tag (tag.id)}
        <option value={tag.id}>
          {tag.name}{#if showSource && tag.source_path}
            · {tag.source_path}{/if}
        </option>
      {/each}
    </optgroup>
  {:else}
    {#each group.tags as tag (tag.id)}
      <option value={tag.id}>
        {tag.namespace ? tag.namespace + '::' : ''}{tag.name}{#if showSource && tag.source_path}
          · {tag.source_path}{/if}
      </option>
    {/each}
  {/if}
{/each}
