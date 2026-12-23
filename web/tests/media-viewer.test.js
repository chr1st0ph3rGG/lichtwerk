import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import MediaViewer from '../src/MediaViewer.svelte';

const image = { id: 8, name: 'first.jpg', kind: 'image', version: 1 };
const previous = { id: 7, name: 'prev.jpg', kind: 'image', version: 1 };
const next = { id: 9, name: 'next.jpg', kind: 'image', version: 1 };

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      if (/^\/api\/asset\/\d+\/label$/.test(path))
        return Response.json({ inferred_person: null, people: [], tags: [] });
      throw Error(`Unexpected request ${path}`);
    })
  );
});

function viewerProps(overrides = {}) {
  return {
    item: image,
    people: [],
    allTags: [],
    onupdate: vi.fn(),
    onclose: vi.fn(),
    onopen: vi.fn(),
    onthumbnailsaved: vi.fn(),
    onstep: vi.fn(),
    previous,
    next,
    ...overrides
  };
}

test('shows image details, navigates, and chooses the thumbnail action', async () => {
  const props = viewerProps();
  const { container } = render(MediaViewer, { props });
  const dialog = container.querySelector('dialog');
  expect(dialog.open).toBe(true);
  expect(screen.getByRole('heading', { name: 'first' })).toBeTruthy();
  expect(screen.getByRole('link', { name: 'Download original' }).getAttribute('href')).toBe(
    '/api/original/8?download=true'
  );

  await fireEvent.click(screen.getByRole('button', { name: 'Next media' }));
  expect(props.onstep).toHaveBeenCalledWith(1);
  expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Previous media' }));
  expect(props.onstep).toHaveBeenLastCalledWith(-1);

  await fireEvent.keyDown(dialog, { key: 'ArrowRight' });
  expect(props.onstep).toHaveBeenLastCalledWith(1);
  await fireEvent.keyDown(dialog, { key: 'ArrowLeft' });
  expect(props.onstep).toHaveBeenLastCalledWith(-1);
  const calls = props.onstep.mock.calls.length;
  await fireEvent.keyDown(dialog, { key: 'ArrowRight', ctrlKey: true });
  await fireEvent.keyDown(dialog, { key: 'ArrowRight', shiftKey: true });
  expect(props.onstep).toHaveBeenCalledTimes(calls);
  const input = document.createElement('input');
  dialog.append(input);
  await fireEvent.keyDown(input, { key: 'ArrowRight', bubbles: true });
  expect(props.onstep).toHaveBeenCalledTimes(calls);
  input.remove();

  const toggle = screen.getByRole('button', { name: 'Photo actions' });
  expect(toggle.getAttribute('aria-expanded')).toBe('false');
  await fireEvent.click(toggle);
  expect(toggle.getAttribute('aria-expanded')).toBe('true');
  const action = screen.getByRole('button', { name: 'Set as tag thumbnail' });
  await fireEvent.focusOut(toggle, { relatedTarget: action });
  expect(screen.getByRole('button', { name: 'Set as tag thumbnail' })).toBeTruthy();
  await fireEvent.focusOut(toggle, { relatedTarget: document.body });
  expect(screen.queryByRole('button', { name: 'Set as tag thumbnail' })).toBeNull();

  await fireEvent.click(toggle);
  await fireEvent.click(screen.getByRole('button', { name: 'Set as tag thumbnail' }));
  const thumbnailDialog = (await screen.findByText('Assign a tag to this photo first.')).closest('dialog');
  expect(thumbnailDialog.open).toBe(true);
  expect(document.activeElement).toBe(toggle);
  expect(screen.queryByRole('button', { name: 'Set as tag thumbnail' })).toBeNull();
  await fireEvent.click(within(thumbnailDialog).getByRole('button', { name: 'Close' }));
  expect(screen.queryByText('Assign a tag to this photo first.')).toBeNull();

  const viewerDialog = screen.getByRole('dialog', { name: 'first' });
  await fireEvent.click(within(viewerDialog).getByRole('button', { name: 'Close' }));
  expect(props.onclose).toHaveBeenCalledOnce();
  expect(dialog.open).toBe(false);
});

test('closes only when a pointer press starts and ends outside the dialog', async () => {
  const outside = viewerProps();
  const first = render(MediaViewer, { props: outside });
  let dialog = first.container.querySelector('dialog');
  dialog.getBoundingClientRect = () => ({ left: 10, right: 100, top: 10, bottom: 100 });
  await fireEvent(dialog, new MouseEvent('pointerdown', { clientX: 5, clientY: 5, bubbles: true }));
  await fireEvent(dialog, new MouseEvent('pointerup', { clientX: 50, clientY: 50, bubbles: true }));
  expect(outside.onclose).not.toHaveBeenCalled();
  await fireEvent(dialog, new MouseEvent('pointerdown', { clientX: 5, clientY: 5, bubbles: true }));
  await fireEvent(dialog, new MouseEvent('pointerup', { clientX: 5, clientY: 5, bubbles: true }));
  expect(outside.onclose).toHaveBeenCalledOnce();
  expect(dialog.open).toBe(false);
  first.unmount();

  const inside = viewerProps();
  const second = render(MediaViewer, { props: inside });
  dialog = second.container.querySelector('dialog');
  dialog.getBoundingClientRect = () => ({ left: 10, right: 100, top: 10, bottom: 100 });
  await fireEvent(dialog, new MouseEvent('pointerdown', { clientX: 50, clientY: 50, bubbles: true }));
  await fireEvent(dialog, new MouseEvent('pointerup', { clientX: 50, clientY: 50, bubbles: true }));
  expect(inside.onclose).not.toHaveBeenCalled();
  expect(dialog.open).toBe(true);
});

test('plays supported videos, falls back after an error, and rejects unsupported formats', async () => {
  const supported = viewerProps({
    item: { id: 9, name: 'clip.mp4', kind: 'video', version: 2 },
    previous: null,
    next: null
  });
  const view = render(MediaViewer, { props: supported });
  const video = view.container.querySelector('video');
  expect(video.getAttribute('poster')).toBe('/api/preview/9/2/grid');
  expect(video.getAttribute('src')).toBe('/api/original/9');
  expect(screen.queryByRole('button', { name: 'Previous media' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Next media' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Photo actions' })).toBeNull();

  await fireEvent.error(video);
  expect(view.container.querySelector('video')).toBeNull();
  await waitFor(() => expect(screen.getByText('This video cannot be played in your browser.')).toBeTruthy());
  view.unmount();

  const unsupported = viewerProps({
    item: { id: 10, name: 'clip.avi', kind: 'video', version: 1 },
    previous: null,
    next: null
  });
  const fallback = render(MediaViewer, { props: unsupported });
  expect(fallback.container.querySelector('video')).toBeNull();
  expect(fallback.container.querySelector('.video-fallback').textContent).toBe(
    'This video cannot be played in your browser.'
  );
});
