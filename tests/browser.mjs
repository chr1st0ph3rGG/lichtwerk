import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || '/usr/bin/chromium',
  args: ['--no-sandbox'],
});
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
const issues = [];
page.on('pageerror', error => issues.push(error.message));
try {
  await page.goto(process.env.TEST_URL || 'http://127.0.0.1:3102');
  await page.getByRole('heading', { name: 'Lichtwerk' }).waitFor();
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.getByLabel('Password', { exact: true }).fill('incorrect-test-password');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await page.getByRole('alert').filter({ hasText: 'Incorrect password' }).waitFor();
  await page.getByLabel('Password', { exact: true }).fill(process.env.TEST_PASSWORD || 'test-only-gallery-password');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await page.getByRole('heading', { name: 'All media' }).waitFor();
  assert.equal(await page.title(), 'Lichtwerk');
  await page.getByRole('button', { name: 'Open direct.jpg' }).locator('img').waitFor();
  await page.getByRole('button', { name: 'Open direct.jpg' }).click();
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('heading', { name: 'direct.jpg' }).waitFor();
  await dialog.getByRole('textbox', { name: 'Add tag', exact: true }).fill('Browser-Test');
  await dialog.getByRole('button', { name: 'Save tag' }).click();
  await dialog.getByRole('button', { name: 'Remove tag Browser-Test' }).waitFor();
  await page.keyboard.press('Escape');
  await page.getByRole('navigation', { name: 'Tags' }).getByRole('button', { name: 'Browser-Test' }).click();
  await page.getByText('1 item shown').waitFor();
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Models' }).click();
  await page.getByRole('button', { name: 'Model B' }).click();
  await page.getByRole('button', { name: 'Open Studio' }).click();
  await page.getByRole('heading', { name: 'Studio' }).waitFor();
  await page.getByRole('button', { name: 'Assignments' }).click();
  await dialog.getByRole('button', { name: 'Remove model Model B' }).waitFor();
  await dialog.getByRole('button', { name: 'Close' }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('button', { name: 'Open menu' }).click();
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Media', exact: true }).click();
  await page.getByRole('button', { name: 'Open clip.mp4' }).click();
  await dialog.locator('video').waitFor();
  assert.equal(await dialog.locator('video').evaluate(video => Boolean(video.currentSrc) || Boolean(video.src)), true);
  assert.deepEqual(issues, []);
  console.log('Chromium: Login, Thumbnail, Tags, model album, dialog, mobile navigation, and video playback passed');
} finally {
  await browser.close();
}
