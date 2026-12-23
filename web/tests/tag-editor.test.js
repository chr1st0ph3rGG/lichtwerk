import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import TagEditor from '../src/TagEditor.svelte';

const tag = { id: 3, name: 'Travel', namespace: 'theme', description: 'Old', manual_order: false };
let requests;
let current;

beforeEach(() => {
  requests = [];
  current = tag;
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({
    fillStyle: '',
    fillRect: vi.fn(),
    drawImage: vi.fn()
  });
  vi.spyOn(HTMLCanvasElement.prototype, 'toBlob').mockImplementation((callback) => {
    callback(new Blob(['jpeg'], { type: 'image/jpeg' }));
  });
  vi.stubGlobal(
    'createImageBitmap',
    vi.fn(async () => ({ width: 200, height: 100, close: vi.fn() }))
  );
});

function mockFetch(handle) {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path, init) => {
      const request = { path, init };
      requests.push(request);
      return handle(request) ?? Response.json(current);
    })
  );
}

async function waitForDescription() {
  const field = screen.getByLabelText('Description');
  await waitFor(() => expect(field.disabled).toBe(false));
  return field;
}

test('loads the description, saves a change, and reports the updated tag', async () => {
  mockFetch(({ path, init }) => {
    if (init?.method === 'POST' && path === '/api/tags/3') current = { ...current, ...JSON.parse(init.body) };
    return undefined;
  });
  const onupdate = vi.fn();
  render(TagEditor, { props: { tag, onupdate, revision: 0 } });

  const field = await waitForDescription();
  expect(field.value).toBe('Old');
  await fireEvent.input(field, { target: { value: 'New' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save description' }));

  await waitFor(() => expect(onupdate).toHaveBeenCalledWith({ ...tag, description: 'New' }));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(post.path).toBe('/api/tags/3');
  expect(JSON.parse(post.init.body)).toEqual({ description: 'New' });
  expect(post.init.headers['X-Gallery-Request']).toBe('1');
});

test('shows a description load failure and keeps the form disabled', async () => {
  mockFetch(() => Response.json({ error: 'Offline' }, { status: 500 }));
  const onupdate = vi.fn();
  render(TagEditor, { props: { tag, onupdate, revision: 0 } });

  expect((await screen.findByRole('alert')).textContent).toBe('Offline');
  expect(screen.getByLabelText('Description').disabled).toBe(true);
  expect(screen.getByRole('button', { name: 'Save description' }).disabled).toBe(true);
});

test('shows a description save failure without reporting an update', async () => {
  mockFetch(({ path, init }) => {
    if (init?.method === 'POST' && path === '/api/tags/3') return Response.json({ error: 'Denied' }, { status: 500 });
    return undefined;
  });
  const onupdate = vi.fn();
  render(TagEditor, { props: { tag, onupdate, revision: 0 } });

  const field = await waitForDescription();
  await fireEvent.input(field, { target: { value: 'New' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save description' }));

  expect((await screen.findByRole('alert')).textContent).toBe('Denied');
  expect(onupdate).not.toHaveBeenCalled();
});

test('saves a cover and refreshes the tag', async () => {
  let covered = false;
  mockFetch(({ path, init }) => {
    if (init?.method === 'POST' && path.startsWith('/api/tags/3/cover')) {
      covered = true;
      return Response.json({});
    }
    return Response.json(covered ? { ...tag, description: 'After cover' } : tag);
  });
  const onupdate = vi.fn();
  render(TagEditor, { props: { tag, onupdate, revision: 0 } });

  const input = await screen.findByLabelText('Upload an image');
  await fireEvent.change(input, { target: { files: [new File(['image'], 'cover.png', { type: 'image/png' })] } });
  await screen.findByLabelText('Thumbnail preview');
  await fireEvent.click(screen.getByRole('button', { name: 'Save thumbnail' }));

  await waitFor(() => expect(onupdate).toHaveBeenCalledWith({ ...tag, description: 'After cover' }));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(post.path).toBe('/api/tags/3/cover?');
});

test('resets the cover to automatic and refreshes the tag', async () => {
  let reset = false;
  mockFetch(({ path, init }) => {
    if (init?.method === 'POST' && path === '/api/tags/3/cover/reset') {
      reset = true;
      return Response.json({});
    }
    return Response.json(reset ? { ...tag, description: 'Automatic' } : tag);
  });
  const onupdate = vi.fn();
  render(TagEditor, { props: { tag, onupdate, revision: 0 } });

  await waitForDescription();
  await fireEvent.click(screen.getByRole('button', { name: 'Use automatic thumbnail' }));

  await waitFor(() => expect(onupdate).toHaveBeenCalledWith({ ...tag, description: 'Automatic' }));
  const resetRequest = requests.find((request) => request.path === '/api/tags/3/cover/reset');
  expect(resetRequest.init.method).toBe('POST');
  expect(resetRequest.init.body).toBe('{}');
});
