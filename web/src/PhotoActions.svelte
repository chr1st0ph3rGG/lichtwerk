<script>
  import { Ellipsis } from 'lucide-svelte';
  import { text } from './i18n.js';

  let { onchoose } = $props();
  let expanded = $state(false);
  let button;
</script>

<div
  class="photo-actions"
  onfocusout={(event) => {
    if (!event.currentTarget.contains(event.relatedTarget)) expanded = false;
  }}
>
  <button
    class="icon-button"
    type="button"
    bind:this={button}
    aria-label={text.photoActions}
    aria-expanded={expanded}
    onclick={() => (expanded = !expanded)}
  >
    <Ellipsis size={21} />
  </button>
  {#if expanded}
    <div class="photo-actions-menu">
      <button
        type="button"
        onclick={() => {
          expanded = false;
          button.focus();
          onchoose();
        }}
      >
        {text.assignThumbnail}
      </button>
    </div>
  {/if}
</div>
