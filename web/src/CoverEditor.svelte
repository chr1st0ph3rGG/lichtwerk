<script>
  import { text } from './i18n.js';

  let { asset = null, tagId, onsaved, onreset, children, site = null } = $props();
  let canvas = $state();
  let image = $state(null);
  let zoom = $state(1);
  let x = $state(50);
  let y = $state(50);
  let crop = $state(false);
  let error = $state('');
  let busy = $state(false);
  let selection = new AbortController();

  $effect(() => {
    if (asset) choose(null, asset);
    return () => {
      selection.abort();
      image?.close();
    };
  });

  $effect(() => {
    if (canvas && image) draw();
  });

  function draw() {
    const context = canvas.getContext('2d');
    context.fillStyle = '#e9ede9';
    context.fillRect(0, 0, 480, 480);
    if (!crop) {
      const scale = 480 / Math.max(image.width, image.height);
      const width = image.width * scale,
        height = image.height * scale;
      context.drawImage(image, (480 - width) / 2, (480 - height) / 2, width, height);
      return null;
    }
    const size = Math.min(image.width, image.height) / zoom;
    const left = ((image.width - size) * x) / 100;
    const top = ((image.height - size) * y) / 100;
    context.drawImage(image, left, top, size, size, 0, 0, 480, 480);
    return [
      Math.floor((left / image.width) * 1000),
      Math.floor((top / image.height) * 1000),
      Math.max(1, Math.floor((size / image.width) * 1000)),
      Math.max(1, Math.floor((size / image.height) * 1000))
    ];
  }

  async function choose(file, source) {
    if (!file && !source) return;
    selection.abort();
    selection = new AbortController();
    const request = selection;
    error = '';
    busy = true;
    try {
      if (source) {
        const url = '/api/preview/' + source.id + '/' + source.version + '/large';
        for (let attempt = 0; attempt < 30 && !request.signal.aborted; attempt++) {
          const response = await fetch(url, { signal: request.signal });
          if (response.status === 200) {
            file = await response.blob();
            break;
          }
          if (response.status !== 202) break;
          await new Promise((resolve) => setTimeout(resolve, 1400));
        }
      }
      if (!file) throw Error(text.coverUnavailable);
      const bitmap = await createImageBitmap(file);
      if (request.signal.aborted) {
        bitmap.close();
        return;
      }
      image?.close();
      image = bitmap;
      zoom = 1;
      x = 50;
      y = 50;
    } catch (cause) {
      if (!request.signal.aborted) error = cause.message;
    } finally {
      if (!request.signal.aborted) busy = false;
    }
  }

  async function saveImage() {
    if (!canvas || !tagId || busy) return;
    error = '';
    busy = true;
    try {
      const cropBounds = draw();
      const params = new URLSearchParams();
      if (asset) params.set('media_id', asset.id);
      if (cropBounds) params.set('crop', JSON.stringify(cropBounds));
      if (site !== null && site !== undefined) params.set('site', site);
      const body = await new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.9));
      if (!body) throw Error(text.coverUnavailable);
      const response = await fetch('/api/tags/' + tagId + '/cover?' + params, {
        method: 'POST',
        headers: { 'Content-Type': 'image/jpeg', 'X-Gallery-Request': '1' },
        body
      });
      if (!response.ok) throw Error((await response.json().catch(() => null))?.error ?? text.requestFailed);
      await onsaved(tagId);
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
    }
  }

  async function reset() {
    busy = true;
    error = '';
    try {
      await onreset();
      image?.close();
      image = null;
    } catch (cause) {
      error = cause.message;
    } finally {
      busy = false;
    }
  }
</script>

{#if !asset}
  <label class="cover-upload">
    {text.uploadCover}
    <input
      type="file"
      accept="image/*"
      disabled={busy}
      onchange={(event) => {
        choose(event.currentTarget.files?.[0]);
        event.currentTarget.value = '';
      }}
    />
  </label>
{/if}
{#if image}
  <canvas bind:this={canvas} width="480" height="480" aria-label={text.cropPreview}></canvas>
  <label class="cover-crop-option"><input type="checkbox" bind:checked={crop} /> {text.cropImage}</label>
  {#if crop}
    <label>{text.zoom}<input type="range" min="1" max="4" step="0.05" bind:value={zoom} /></label>
    <label>{text.horizontalPosition}<input type="range" min="0" max="100" bind:value={x} /></label>
    <label>{text.verticalPosition}<input type="range" min="0" max="100" bind:value={y} /></label>
  {/if}
{:else if asset && busy}
  <p role="status">{text.loading}</p>
{:else}
  {@render children?.()}
{/if}
<div class="cover-actions">
  {#if onreset}
    <button class="secondary" disabled={busy} onclick={reset}>{text.automaticThumbnail}</button>
  {/if}
  <button class="primary" disabled={busy || !image || !tagId} onclick={saveImage}>{text.saveThumbnail}</button>
</div>
{#if error}<p class="error" role="alert">{error}</p>{/if}
