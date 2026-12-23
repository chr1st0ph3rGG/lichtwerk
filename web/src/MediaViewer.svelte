<script>
  import { onMount } from 'svelte';
  import { ChevronLeft, ChevronRight, Download, X } from 'lucide-svelte';
  import { text, mediaTitle } from './i18n.js';
  import AssignThumbnail from './AssignThumbnail.svelte';
  import LabelEditor from './LabelEditor.svelte';
  import PhotoActions from './PhotoActions.svelte';
  import Preview from './Preview.svelte';

  let { item, people, allTags, onupdate, onclose, onopen, onthumbnailsaved, onstep, previous, next } = $props();
  let dialog;
  let closeButton;
  let failedVideo = $state(null);
  let thumbnailAsset = $state(null);
  let pointerOutside = false;

  onMount(() => {
    dialog.showModal();
    closeButton.focus();
  });

  function step(direction) {
    // The photo action button can disappear when the next item is a video.
    closeButton.focus({ preventScroll: true });
    onstep(direction);
  }

  function outside(event) {
    const rect = dialog.getBoundingClientRect();
    return (
      event.clientX < rect.left ||
      event.clientX >= rect.right ||
      event.clientY < rect.top ||
      event.clientY >= rect.bottom
    );
  }

  function keys(event) {
    if (
      event.altKey ||
      event.ctrlKey ||
      event.metaKey ||
      event.shiftKey ||
      event.target.closest?.('input, textarea, select, video, [contenteditable]')
    )
      return;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      step(event.key === 'ArrowLeft' ? -1 : 1);
    }
  }
</script>

<dialog
  class="media-viewer"
  bind:this={dialog}
  {onclose}
  aria-labelledby="dialog-title"
  onkeydown={keys}
  onpointerdown={(event) => (pointerOutside = outside(event))}
  onpointerup={(event) => {
    if (pointerOutside && outside(event)) dialog.close();
    pointerOutside = false;
  }}
>
  <div class="media-viewer-layout">
    <div class="viewer">
      {#key item.id + '-' + item.version}
        {#if item.kind === 'video' && failedVideo !== item.id && /\.(mp4|m4v|webm|mov)$/i.test(item.name)}
          <video
            controls
            playsinline
            preload="metadata"
            onerror={() => (failedVideo = item.id)}
            poster={'/api/preview/' + item.id + '/' + item.version + '/grid'}
            src={'/api/original/' + item.id}
          >
            <track kind="captions" />
          </video>
        {:else}
          <Preview
            id={item.id}
            version={item.version}
            kind={item.kind}
            variant={item.kind === 'video' ? 'grid' : 'large'}
            alt={mediaTitle(item.name)}
          />
          {#if item.kind === 'video'}<p class="video-fallback">{text.videoUnsupported}</p>{/if}
        {/if}
        {#if item.kind === 'image'}<PhotoActions onchoose={() => (thumbnailAsset = item)} />{/if}
      {/key}
      {#if previous}
        <button class="icon-button viewer-previous" aria-label={text.previousMedia} onclick={() => step(-1)}>
          <ChevronLeft size={24} />
        </button>
      {/if}
      {#if next}
        <button class="icon-button viewer-next" aria-label={text.nextMedia} onclick={() => step(1)}>
          <ChevronRight size={24} />
        </button>
      {/if}
    </div>
    <div class="media-details">
      <h2 id="dialog-title">{mediaTitle(item.name)}</h2>
      <div class="media-details-content">
        <a class="secondary" href={'/api/original/' + item.id + '?download=true'}>
          <Download size={17} />
          {text.downloadOriginal}
        </a>
        {#key item.id}
          <LabelEditor target="asset" id={item.id} {people} {allTags} {onupdate} {onopen} />
        {/key}
      </div>
    </div>
    <button
      class="icon-button viewer-close"
      bind:this={closeButton}
      aria-label={text.close}
      onclick={() => dialog.close()}
    >
      <X size={20} />
    </button>
  </div>
</dialog>

{#if thumbnailAsset}
  <AssignThumbnail
    asset={thumbnailAsset}
    onclose={() => (thumbnailAsset = null)}
    onsaved={() => onthumbnailsaved?.()}
  />
{/if}
