import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { expect, test, vi } from 'vitest';
import App from '../src/App.svelte';

const first = { id: 8, name: 'first.jpg', kind: 'image', version: 1 };
const middle = { id: 7, name: 'middle.jpg', kind: 'image', version: 1 };
const last = { id: 6, name: 'last.mp4', kind: 'video', version: 1 };
const options = {
  people: [{ id: 11, namespace: 'person', name: 'Ada' }],
  tags: [{ id: 12, namespace: 'theme', name: 'Travel' }],
  albums: [],
};

function mockGallery({ signedIn = true, setupComplete = true, sourceOnline = true, authRequired = true } = {}) {
  const requests = [];
  const fetch = vi.fn(async (path, init) => {
    const { pathname, searchParams } = new URL(path, 'http://localhost');
    requests.push({ pathname, searchParams, init });
    switch (pathname) {
      case '/api/session':
        return signedIn ? Response.json({ authenticated: true, auth_required: authRequired }) : Response.json({ code: 'sign_in_required' }, { status: 401 });
      case '/api/login':
        return JSON.parse(init.body).password === 'valid-password'
          ? Response.json({ authenticated: true })
          : Response.json({ code: 'invalid_password' }, { status: 401 });
      case '/api/options':
        return Response.json(options);
      case '/api/status':
        return Response.json({ state: 'done', setup_complete: setupComplete, source_online: sourceOnline });
      case '/api/setup':
        setupComplete = true;
        return Response.json({ setup_complete: true });
      case '/api/media':
        if (searchParams.has('before')) return Response.json({ items: [last], next: null });
        if (searchParams.get('kind') === 'video') return Response.json({ items: [last], next: null });
        return Response.json({ items: [first, middle], next: middle.id });
      case '/api/media/labels':
        return Response.json({ changed: 3 });
      default:
        throw Error(`Unexpected request ${path}`);
    }
  });
  vi.stubGlobal('fetch', fetch);
  return requests;
}

const button = name => screen.getByRole('button', { name, exact: true });

test('extends selection across pages and submits the selected IDs to bulk tagging', async () => {
  const requests = mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await user.click(button('Select first.jpg'));
  await user.click(button('Load more'));
  await fireEvent.click(await screen.findByRole('button', { name: 'Select last.mp4' }), { shiftKey: true });
  expect(button('Select middle.jpg').getAttribute('aria-pressed')).toBe('true');
  await user.click(button('Tag selected media'));
  await user.click(screen.getByRole('checkbox', { name: 'theme::Travel' }));
  await user.click(button('Add tags'));

  await waitFor(() => {
    const request = requests.find(entry => entry.pathname === '/api/media/labels');
    expect(JSON.parse(request.init.body)).toEqual({
      media_ids: [8, 7, 6], tag_ids: [12], new_tag: null, remove: false,
    });
    expect(request.init.headers['X-Gallery-Request']).toBe('1');
  });
  await waitFor(() => expect(button('Tag selected media').disabled).toBe(true));
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('combines filters and clears the previous selection when results change', async () => {
  const requests = mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await user.click(button('Select first.jpg'));
  await user.click(button('Filters'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Person' }), '11');
  await user.click(button('Travel'));
  await user.click(button('Videos'));
  await user.type(screen.getByRole('searchbox', { name: 'Search media' }), 'last & clip');

  await waitFor(() => {
    const request = requests.filter(entry => entry.pathname === '/api/media').at(-1);
    expect(Object.fromEntries(request.searchParams)).toEqual({
      person: '11', tags: '12', kind: 'video', q: 'last & clip',
    });
  });
  const result = await screen.findByRole('button', { name: 'Select last.mp4' });
  expect(result.getAttribute('aria-pressed')).toBe('false');
  expect(button('Tag selected media').disabled).toBe(true);
});

test('select-all ignores text inputs and Escape exits selection mode', async () => {
  mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await fireEvent.keyDown(screen.getByRole('searchbox', { name: 'Search media' }), { key: 'a', ctrlKey: true });
  expect(button('Select first.jpg').getAttribute('aria-pressed')).toBe('false');
  await fireEvent.keyDown(button('Select first.jpg'), { key: 'a', ctrlKey: true });
  expect(button('Select first.jpg').getAttribute('aria-pressed')).toBe('true');
  expect(button('Select middle.jpg').getAttribute('aria-pressed')).toBe('true');
  await fireEvent.keyDown(button('Select first.jpg'), { key: 'Escape' });
  expect(button('Open first.jpg')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Tag selected media' })).toBeNull();
});

test('shows a rejected login and enters the gallery after a successful retry', async () => {
  mockGallery({ signedIn: false });
  const user = userEvent.setup();
  render(App);

  const password = await screen.findByLabelText('Password');
  await user.type(password, 'wrong');
  await user.click(button('Sign in'));
  await screen.findByText('Incorrect password');
  await user.clear(password);
  await user.type(password, 'valid-password');
  await user.click(button('Sign in'));
  expect(await screen.findByRole('heading', { name: 'All media' })).toBeTruthy();
});

test('waits for confirmation before starting the first scan', async () => {
  const requests = mockGallery({ setupComplete: false });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'Initial setup' });
  expect(requests.some(entry => ['/api/setup', '/api/scan', '/api/media'].includes(entry.pathname))).toBe(false);
  await user.click(await screen.findByRole('button', { name: 'Start first scan' }));
  await screen.findByRole('heading', { name: 'All media' });
  const starts = requests.filter(entry => entry.pathname === '/api/setup');
  expect(starts).toHaveLength(1);
  expect(starts[0].init.method).toBe('POST');
  expect(requests.some(entry => entry.pathname === '/api/scan')).toBe(false);
});

test('disables confirmation when the media source is unavailable', async () => {
  const requests = mockGallery({ setupComplete: false, sourceOnline: false });
  const user = userEvent.setup();
  render(App);

  const start = await screen.findByRole('button', { name: 'Start first scan' });
  expect(start.disabled).toBe(true);
  await user.click(start);
  expect(requests.some(entry => entry.pathname === '/api/setup')).toBe(false);
});

test('opens the library directly when password protection is off', async () => {
  const requests = mockGallery({ authRequired: false });
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  expect(screen.queryByLabelText('Password')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Sign out' })).toBeNull();
  expect(requests.some(entry => entry.pathname === '/api/login')).toBe(false);
});

test('opens the settings dialog from the header on any page', async () => {
  mockGallery();
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  await user.click(button('Open settings'));

  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Light' }).getAttribute('aria-pressed')).toBe('true');

  await user.click(screen.getByRole('button', { name: 'Dark' }));
  expect(document.documentElement.dataset.theme).toBe('dark');
  await user.click(screen.getByRole('button', { name: 'Close' }));

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await user.click(button('Photos'));
  await user.click(button('Open settings'));

  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();
});

test('renders the brand mark inline instead of a static image file', async () => {
  mockGallery();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  const brand = screen.getByRole('button', { name: 'Lichtwerk' });
  expect(brand.querySelector('svg.brand-mark')).toBeTruthy();
  expect(brand.querySelector('svg.brand-mark rect')).toBeTruthy();
  expect(brand.querySelector('img')).toBeNull();
});
