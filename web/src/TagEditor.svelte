<script>
  import { text } from './i18n.js';
  import { tick } from 'svelte';
  import TagThumbnail from './TagThumbnail.svelte';

  let { tag, api, onupdate, revision } = $props();
  let description = $state('');
  let descriptionReady = $state(false);
  let query = $state('');
  let photos = $state([]);
  let canvas = $state();
  let image = $state(null);
  let photoId = $state(null);
  let zoom = $state(1);
  let x = $state(50);
  let y = $state(50);
  let crop = $state(false);
  let error = $state('');
  let busy = $state(false);
  let selection = new AbortController();

  $effect(() => {
    const request = new AbortController();
    descriptionReady = false;
    api(`/tags/${tag.id}`, { signal: request.signal })
      .then(result => {
        if (request.signal.aborted) return;
        description = result.description ?? '';
        descriptionReady = true;
      })
      .catch(cause => { if (!request.signal.aborted) error = cause.message; });
    return () => request.abort();
  });

  $effect(() => {
    const search = query.trim();
    const request = new AbortController();
    const timer = setTimeout(() => {
      const filter = search ? 'q=' + encodeURIComponent(search) : 'gallery=' + tag.id;
      api('/media?kind=image&limit=100&' + filter, { signal: request.signal })
        .then(result => photos = result.items)
        .catch(cause => { if (!request.signal.aborted) error = cause.message; });
    }, search ? 220 : 0);
    return () => { clearTimeout(timer); request.abort(); };
  });

  $effect(() => {
    if (canvas && image) draw();
  });

  $effect(() => () => {
    selection.abort();
    image?.close();
  });

  function draw() {
    const context = canvas.getContext('2d');
    context.fillStyle = '#e9ede9';
    context.fillRect(0, 0, 480, 480);
    if (!crop) {
      const scale = 480 / Math.max(image.width, image.height);
      const width = image.width * scale, height = image.height * scale;
      context.drawImage(image, (480 - width) / 2, (480 - height) / 2, width, height);
      return null;
    }
    const size = Math.min(image.width, image.height) / zoom;
    const left = (image.width - size) * x / 100;
    const top = (image.height - size) * y / 100;
    context.drawImage(image, left, top, size, size, 0, 0, 480, 480);
    return [Math.floor(left / image.width * 1000), Math.floor(top / image.height * 1000),
      Math.max(1, Math.floor(size / image.width * 1000)), Math.max(1, Math.floor(size / image.height * 1000))];
  }

  async function choose(file, asset) {
    if (!file && !asset) return;
    selection.abort();
    selection = new AbortController();
    const request = selection;
    error = '';
    busy = true;
    try {
      if (asset) {
        const url = `/api/preview/${asset.id}/${asset.version}/large`;
        for (let attempt = 0; attempt < 12; attempt++) {
          const response = await fetch(url, { signal: request.signal });
          if (response.status === 200) { file = await response.blob(); break; }
          if (response.status !== 202) break;
          await new Promise(resolve => setTimeout(resolve, 750));
        }
      }
      if (!file) throw Error(text.coverUnavailable);
      const bitmap = await createImageBitmap(file);
      if (request.signal.aborted) { bitmap.close(); return; }
      image?.close();
      image = bitmap;
      photoId = asset?.id ?? null;
      zoom = 1;
      x = 50;
      y = 50;
      await tick();
    } catch (cause) {
      if (!request.signal.aborted) error = cause.message;
    } finally { if (!request.signal.aborted) busy = false; }
  }

  async function saveDescription(event) {
    event.preventDefault();
    if (!descriptionReady) return;
    error = '';
    try {
      await onupdate(await api(`/tags/${tag.id}`, { body: { description } }));
    } catch (cause) { error = cause.message; }
  }

  async function saveImage() {
    if (!canvas || busy) return;
    error = '';
    busy = true;
    try {
      const selection = draw();
      const params = new URLSearchParams();
      if (photoId) params.set('media_id', photoId);
      if (selection) params.set('crop', JSON.stringify(selection));
      const body = await new Promise(resolve => canvas.toBlob(resolve, 'image/jpeg', 0.9));
      const response = await fetch(`/api/tags/${tag.id}/cover?${params}`, {
        method: 'POST', headers: { 'Content-Type': 'image/jpeg', 'X-Gallery-Request': '1' }, body,
      });
      if (!response.ok) throw Error((await response.json().catch(() => null))?.error ?? text.requestFailed);
      await onupdate(await api(`/tags/${tag.id}`));
    } catch (cause) { error = cause.message; }
    finally { busy = false; }
  }

  async function reset() {
    error = '';
    try {
      await api(`/tags/${tag.id}/cover/reset`, { body: {} });
      image?.close();
      image = null;
      await onupdate(await api(`/tags/${tag.id}`));
    } catch (cause) { error = cause.message; }
  }
</script>

<form class="tag-description-editor" onsubmit={saveDescription}>
  <label for="tag-description">{text.description}</label>
  <textarea id="tag-description" rows="3" maxlength="4000" bind:value={description} disabled={!descriptionReady}></textarea>
  <button class="secondary" disabled={!descriptionReady}>{text.saveDescription}</button>
</form>

<section class="tag-cover-editor">
  <h3>{text.thumbnail}</h3>
  <div class="cover-edit-fields">
    <label>{text.searchCoverPhotos}<input type="search" bind:value={query} /></label>
    <label>{text.chooseCoverPhoto}
      <select onchange={event => choose(null, photos.find(photo => photo.id === Number(event.currentTarget.value)))}>
        <option value="">{text.chooseCoverPhoto}</option>
        {#each photos as photo (photo.id)}<option value={photo.id}>{photo.name}</option>{/each}
      </select>
    </label>
    <label>{text.uploadCover}<input type="file" accept="image/*" onchange={event => choose(event.currentTarget.files?.[0])} /></label>
  </div>
  {#if image}
    <canvas bind:this={canvas} width="480" height="480" aria-label={text.cropPreview}></canvas>
    <label class="cover-crop-option"><input type="checkbox" bind:checked={crop} /> {text.cropImage}</label>
    {#if crop}
      <label>{text.zoom}<input type="range" min="1" max="4" step="0.05" bind:value={zoom} /></label>
      <label>{text.horizontalPosition}<input type="range" min="0" max="100" bind:value={x} /></label>
      <label>{text.verticalPosition}<input type="range" min="0" max="100" bind:value={y} /></label>
    {/if}
  {:else}
    <div class="current-cover"><TagThumbnail id={tag.id} {revision} /></div>
  {/if}
  <div class="cover-actions">
    <button class="secondary" disabled={busy} onclick={reset}>{text.automaticThumbnail}</button>
    <button class="primary" disabled={busy || !image} onclick={saveImage}>{text.saveThumbnail}</button>
  </div>
</section>
{#if error}<p class="error" role="alert">{error}</p>{/if}
