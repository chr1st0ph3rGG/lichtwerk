import { render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, test, vi } from 'vitest';
import AssignThumbnail from '../src/AssignThumbnail.svelte';

const inferred = { id: 30, name: 'Inferred', namespace: 'person', description: null, source_path: null };
const ada = { id: 21, name: 'Ada', namespace: 'person', description: null, source_path: null };
const travel = { id: 12, name: 'Travel', namespace: 'theme', description: null, source_path: null };
const asset = { id: 8, name: 'photo.png', kind: 'image', version: 2 };
let requests;

beforeEach(() => {
  requests = [];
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
      return handle(request);
    })
  );
}

test('lists assigned tags without duplicates and saves a cover from the asset', async () => {
  mockFetch(({ path, init }) => {
    if (path === '/api/asset/8/label') {
      return Response.json({ inferred_person: inferred, people: [inferred, ada], tags: [travel] });
    }
    if (path === '/api/preview/8/2/large') return new Response('preview', { status: 200 });
    if (init?.method === 'POST' && path.startsWith('/api/tags/12/cover')) return Response.json({});
    throw Error(`Unexpected request ${path}`);
  });
  const onsaved = vi.fn(async () => {});
  const onclose = vi.fn();
  const user = userEvent.setup();
  render(AssignThumbnail, { props: { asset, onsaved, onclose } });

  const select = await screen.findByRole('combobox', { name: 'Assigned tag' });
  const options = [...select.querySelectorAll('option')].map((option) => option.textContent.trim());
  expect(options).toEqual(['Choose an assigned tag', 'Inferred', 'Ada', 'theme::Travel']);
  await user.selectOptions(select, '12');
  expect(await screen.findByLabelText('Thumbnail preview')).toBeTruthy();
  await user.click(screen.getByRole('button', { name: 'Save thumbnail' }));

  await waitFor(() => expect(onsaved).toHaveBeenCalledWith(12));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(post.path).toBe('/api/tags/12/cover?media_id=8');
  expect(post.init.headers['X-Gallery-Request']).toBe('1');
  await waitFor(() => expect(onclose).toHaveBeenCalled());
});

test('shows the empty state when no tags are assigned', async () => {
  mockFetch(() => Response.json({ inferred_person: null, people: [], tags: [] }));
  render(AssignThumbnail, { props: { asset, onsaved: vi.fn(), onclose: vi.fn() } });

  expect(await screen.findByText('Assign a tag to this photo first.')).toBeTruthy();
});

test('shows the loading status and reports a label API error', async () => {
  mockFetch(() => new Promise(() => {}));
  const view = render(AssignThumbnail, { props: { asset, onsaved: vi.fn(), onclose: vi.fn() } });
  expect(screen.getByRole('status').textContent).toBe('Loading…');
  view.unmount();

  mockFetch(() => Response.json({ error: 'Unavailable' }, { status: 503 }));
  render(AssignThumbnail, { props: { asset, onsaved: vi.fn(), onclose: vi.fn() } });
  expect((await screen.findByRole('alert')).textContent).toBe('Unavailable');
});
