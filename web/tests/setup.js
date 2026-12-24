import { cleanup } from '@testing-library/svelte';
import { afterEach, vi } from 'vitest';
import { invalidatePreviews } from '../src/previewCache.svelte.js';

afterEach(() => {
  cleanup();
  invalidatePreviews();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

// jsdom does not calculate layout or deliver observer notifications.
class Observer {
  observe() {}
  disconnect() {}
}

globalThis.ResizeObserver = Observer;
globalThis.IntersectionObserver = Observer;
window.scrollTo = () => {};

const dialog = window.HTMLDialogElement.prototype;
dialog.showModal ??= function () {
  this.open = true;
};
dialog.close ??= function () {
  if (!this.open) return;
  this.open = false;
  this.dispatchEvent(new Event('close'));
};
