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
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'People' }).click();
  await page.getByRole('button', { name: 'Person B' }).click();
  await page.getByRole('button', { name: 'Open Studio · Person A/Studio', exact: true }).click();
  await page.getByRole('heading', { name: 'Studio' }).waitFor();
  await page.getByRole('button', { name: 'Assignments' }).click();
  await dialog.getByRole('button', { name: 'Remove Person B assignment' }).waitFor();
  await dialog.getByRole('button', { name: 'Close' }).click();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('button', { name: 'Open menu' }).click();
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Media', exact: true }).click();
  await page.getByRole('button', { name: 'Open clip.mp4' }).click();
  await dialog.locator('video').waitFor();
  assert.equal(await dialog.locator('video').evaluate(video => Boolean(video.currentSrc) || Boolean(video.src)), true);
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1280, height: 900 });
  const hasTagFixture = await page.getByRole('navigation', { name: 'Tags' })
    .getByRole('button', { name: 'theme::Library review', exact: true }).count();
  if (hasTagFixture) {
    await page.getByRole('navigation', { name: 'Tags' })
      .getByRole('button', { name: 'theme::Library review', exact: true }).click();
    await page.getByRole('heading', { name: 'Library review', exact: true }).waitFor();
    await page.getByText('Notes for this collection', { exact: true }).waitFor();
    await page.getByRole('button', { name: 'Edit tag' }).click();
    await dialog.getByLabel('Description', { exact: true }).fill('Updated from Chromium');
    await dialog.getByRole('button', { name: 'Save description' }).click();
    await page.locator('.tag-description').filter({ hasText: 'Updated from Chromium' }).waitFor();
    const encoded = await page.evaluate(() => {
      const canvas = document.createElement('canvas');
      canvas.width = 64;
      canvas.height = 96;
      const context = canvas.getContext('2d');
      context.fillStyle = '#294f42';
      context.fillRect(0, 0, 64, 96);
      return canvas.toDataURL('image/png').split(',')[1];
    });
    await dialog.getByLabel('Upload an image').setInputFiles({
      name: 'test-cover.png', mimeType: 'image/png', buffer: Buffer.from(encoded, 'base64'),
    });
    await dialog.getByLabel('Crop image').check();
    const saved = page.waitForResponse(response => response.url().includes('/cover?') && response.request().method() === 'POST');
    await dialog.getByRole('button', { name: 'Save thumbnail' }).click();
    assert.equal((await saved).status(), 200);
    await dialog.getByRole('button', { name: 'Close' }).click();
    await page.getByRole('button', { name: 'Reorder media' }).click();
    const before = await page.locator('.media-card').evaluateAll(cards => cards.map(card => card.getAttribute('aria-label')));
    await page.getByRole('button', {name: 'Move ' + before[1].slice(5) + ' earlier', exact: true}).click();
    await page.waitForFunction(first => document.querySelector('.media-card')?.getAttribute('aria-label') === first, before[1]);
  }
  assert.deepEqual(issues, []);
  console.log('Chromium: login, thumbnails, tags, shared albums, dialogs, mobile navigation, and video playback passed');
} finally {
  await browser.close();
}
