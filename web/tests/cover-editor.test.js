import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import CoverEditor from '../src/CoverEditor.svelte';

let context;
let bitmaps;
let bitmapWidth;
let bitmapHeight;

beforeEach(() => {
  bitmapWidth = 200;
  bitmapHeight = 100;
  bitmaps = [];
  context = { fillStyle: '', fillRect: vi.fn(), drawImage: vi.fn() };
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context);
  vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((callback) => {
    callback(new Blob(['jpeg'], { type: 'image/jpeg' }));
  });
  vi.stubGlobal(
    'createImageBitmap',
    vi.fn(async () => {
      const bitmap = { width: bitmapWidth, height: bitmapHeight, close: vi.fn() };
      bitmaps.push(bitmap);
      return bitmap;
    })
  );
});

afterEach(() => {
  vi.useRealTimers();
});

function upload(file = new File(['image'], 'cover.png', { type: 'image/png' })) {
  const input = screen.getByLabelText('Upload an image');
  return fireEvent.change(input, { target: { files: [file] } });
}

test('uploads an image and saves it as the tag cover', async () => {
  const fetch = vi.fn(async () => Response.json({}));
  vi.stubGlobal('fetch', fetch);
  const onsaved = vi.fn();
  render(CoverEditor, { props: { tagId: 5, onsaved } });

  await upload();
  expect(await screen.findByLabelText('Thumbnail preview')).toBeTruthy();
  expect(context.fillRect).toHaveBeenCalledWith(0, 0, 480, 480);
  expect(context.drawImage).toHaveBeenCalledWith(bitmaps[0], 0, 120, 480, 240);

  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));
  await waitFor(() => expect(onsaved).toHaveBeenCalledWith(5));
  expect(fetch).toHaveBeenCalledWith(
    '/api/tags/5/cover?',
    expect.objectContaining({
      method: 'POST',
      headers: { 'Content-Type': 'image/jpeg', 'X-Gallery-Request': '1' },
      body: expect.any(Blob)
    })
  );
});

test('saves an upload with the site context for a site album cover', async () => {
  const fetch = vi.fn(async () => Response.json({}));
  vi.stubGlobal('fetch', fetch);
  const onsaved = vi.fn();
  render(CoverEditor, { props: { tagId: 5, site: 9, onsaved } });

  await upload();
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));
  await waitFor(() => expect(onsaved).toHaveBeenCalledWith(5));
  expect(fetch.mock.calls[0][0]).toBe('/api/tags/5/cover?site=9');
});

test('saves cropped bounds, zoom, and position', async () => {
  const fetch = vi.fn(async () => Response.json({}));
  vi.stubGlobal('fetch', fetch);
  render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });

  await upload();
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('checkbox', { name: 'Crop image' }));
  await fireEvent.input(screen.getByLabelText('Zoom'), { target: { value: '2' } });
  await fireEvent.input(screen.getByLabelText('Horizontal position'), { target: { value: '25' } });
  await fireEvent.input(screen.getByLabelText('Vertical position'), { target: { value: '75' } });

  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));
  await waitFor(() => expect(fetch).toHaveBeenCalled());
  const url = new URL(fetch.mock.calls[0][0], 'http://localhost');
  expect(JSON.parse(url.searchParams.get('crop'))).toEqual([187, 375, 250, 500]);
  expect(context.drawImage).toHaveBeenLastCalledWith(bitmaps[0], 37.5, 37.5, 50, 50, 0, 0, 480, 480);
});

test('shows the API error and keeps the editor usable', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ error: 'Too large' }, { status: 400 }))
  );
  render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });

  await upload();
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));

  expect((await screen.findByRole('alert')).textContent).toBe('Too large');
  expect(screen.getByRole('button', { name: 'Save thumbnail' }).disabled).toBe(false);
});

test('falls back to the request failed message when the error body is not JSON', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('<html>Bad gateway</html>', { status: 502 }))
  );
  render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });

  await upload();
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));

  expect((await screen.findByRole('alert')).textContent).toBe('Request failed');
  expect(screen.getByRole('button', { name: 'Save thumbnail' }).disabled).toBe(false);
});

test('polls a queued asset preview and saves it with the media id', async () => {
  vi.useFakeTimers();
  let previewCalls = 0;
  const fetch = vi.fn(async (path) => {
    if (path === '/api/preview/8/2/large') {
      previewCalls++;
      return previewCalls === 1 ? new Response(null, { status: 202 }) : new Response('preview', { status: 200 });
    }
    return Response.json({});
  });
  vi.stubGlobal('fetch', fetch);
  const onsaved = vi.fn();
  const { container } = render(CoverEditor, {
    props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved }
  });

  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(fetch).toHaveBeenCalledWith('/api/preview/8/2/large', { signal: expect.any(AbortSignal) });
  expect(screen.getByRole('status').textContent).toBe('Loading…');
  await vi.advanceTimersByTimeAsync(1400);
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(2);
  expect(container.querySelector('canvas')).toBeTruthy();

  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));
  await vi.advanceTimersByTimeAsync(0);
  const save = fetch.mock.calls.find(([path]) => String(path).startsWith('/api/tags/5/cover'));
  expect(save[0]).toBe('/api/tags/5/cover?media_id=8');
  expect(onsaved).toHaveBeenCalledWith(5);
});

test('stops polling after thirty queued preview responses and reports the photo unavailable', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response(null, { status: 202 }));
  vi.stubGlobal('fetch', fetch);
  render(CoverEditor, { props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn() } });

  await vi.advanceTimersByTimeAsync(45000);
  expect(fetch).toHaveBeenCalledTimes(30);
  expect(screen.getByRole('alert').textContent).toBe('The photo is currently unavailable.');
  expect(screen.queryByRole('status')).toBeNull();
  await vi.advanceTimersByTimeAsync(10000);
  expect(fetch).toHaveBeenCalledTimes(30);
});

test('stops polling when unmounted during the queued preview backoff', async () => {
  vi.useFakeTimers();
  const fetch = vi.fn(async () => new Response(null, { status: 202 }));
  vi.stubGlobal('fetch', fetch);
  const view = render(CoverEditor, {
    props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn() }
  });

  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  const signal = fetch.mock.calls[0][1].signal;
  view.unmount();
  expect(signal.aborted).toBe(true);
  await vi.advanceTimersByTimeAsync(10000);
  expect(fetch).toHaveBeenCalledTimes(1);
});

test('reports an unavailable asset preview', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response(null, { status: 404 }))
  );
  render(CoverEditor, { props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn() } });

  expect((await screen.findByRole('alert')).textContent).toBe('The photo is currently unavailable.');
  expect(screen.getByRole('button', { name: 'Save thumbnail' }).disabled).toBe(true);
});

test('reports a failure when the canvas cannot produce a blob', async () => {
  vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((callback) => callback(null));
  render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });

  await upload();
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));

  expect((await screen.findByRole('alert')).textContent).toBe('The photo is currently unavailable.');
  expect(screen.getByRole('button', { name: 'Save thumbnail' }).disabled).toBe(false);
});

test('runs the reset callback and clears the preview', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('preview', { status: 200 }))
  );
  const onreset = vi.fn(async () => {});
  const { container } = render(CoverEditor, {
    props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn(), onreset }
  });

  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Use automatic thumbnail' }));

  expect(onreset).toHaveBeenCalledOnce();
  await waitFor(() => expect(container.querySelector('canvas')).toBeNull());
});

test('shows an error when resetting the cover fails', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('preview', { status: 200 }))
  );
  const onreset = vi.fn(async () => {
    throw Error('Reset failed');
  });
  render(CoverEditor, { props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn(), onreset } });

  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Use automatic thumbnail' }));

  expect((await screen.findByRole('alert')).textContent).toBe('Reset failed');
});

test('aborts a pending preview request and closes the bitmap on unmount', async () => {
  const fetch = vi.fn(() => new Promise(() => {}));
  vi.stubGlobal('fetch', fetch);
  const view = render(CoverEditor, {
    props: { asset: { id: 8, version: 2 }, tagId: 5, onsaved: vi.fn() }
  });
  await waitFor(() => expect(fetch).toHaveBeenCalled());
  const signal = fetch.mock.calls[0][1].signal;
  view.unmount();
  expect(signal.aborted).toBe(true);

  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('preview', { status: 200 }))
  );
  const second = render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });
  await upload();
  await screen.findByLabelText('Thumbnail preview');
  const firstBitmap = bitmaps[bitmaps.length - 1];
  await upload();
  await waitFor(() => expect(firstBitmap.close).toHaveBeenCalledOnce());
  second.unmount();
  expect(bitmaps[bitmaps.length - 1].close).toHaveBeenCalledOnce();
});

test('closes a bitmap that resolves after the component is aborted', async () => {
  let resolveBitmap;
  const bitmap = { width: 200, height: 100, close: vi.fn() };
  vi.stubGlobal(
    'createImageBitmap',
    vi.fn(() => new Promise((resolve) => (resolveBitmap = resolve)))
  );
  const view = render(CoverEditor, { props: { tagId: 5, onsaved: vi.fn() } });

  await upload();
  view.unmount();
  resolveBitmap(bitmap);
  await Promise.resolve();
  await Promise.resolve();
  expect(bitmap.close).toHaveBeenCalledOnce();
});
