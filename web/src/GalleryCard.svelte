<script>
  import { ArrowDown, ArrowUp, Check } from 'lucide-svelte';
  import { format, text } from './i18n.js';

  let {
    item,
    title,
    tooltip = title,
    label,
    open,
    select = null,
    selected = false,
    move = null,
    moving = false,
    media,
    meta = null
  } = $props();
</script>

<div class="media-tile">
  <button
    class="media-card"
    class:media-selected={select && selected}
    onclick={(event) => (select ? select(item, event.shiftKey) : open(item))}
    aria-label={label}
    aria-pressed={select ? selected : undefined}
  >
    <div class="card-image">
      {#if select}
        <span class="media-selection-mark" aria-hidden="true">
          {#if selected}<Check size={16} />{/if}
        </span>
      {/if}
      {@render media()}
    </div>
    <div class="card-copy">
      <strong title={tooltip}>{title}</strong>
      {@render meta?.()}
    </div>
  </button>
  {#if move}
    <div class="card-order">
      <button
        class="icon-button"
        disabled={moving}
        aria-label={format(text.earlier, { name: item.name })}
        onclick={() => move(item, -1)}
      >
        <ArrowUp size={15} />
      </button>
      <button
        class="icon-button"
        disabled={moving}
        aria-label={format(text.later, { name: item.name })}
        onclick={() => move(item, 1)}
      >
        <ArrowDown size={15} />
      </button>
    </div>
  {/if}
</div>
