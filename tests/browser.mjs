import { chromium } from 'playwright-core';
import assert from 'node:assert/strict';

const browser = await chromium.launch({
  executablePath: process.env.CHROMIUM || '/usr/bin/chromium',
  args: ['--no-sandbox'],
});
const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
const waitForCards = count => page.waitForFunction(
  expected => document.querySelectorAll('.media-card').length === expected, count,
);
const issues = [];
page.on('pageerror', error => issues.push(error.message));
const cardLook = async (card, hover = false) => {
  if (hover) {
    await card.hover();
    await page.waitForTimeout(200);
  }
  const look = await card.evaluate(element => {
    const style = getComputedStyle(element);
    const copy = getComputedStyle(element.querySelector('.card-copy'));
    const title = getComputedStyle(element.querySelector('.card-copy strong'));
    const badge = getComputedStyle(element.querySelector('.image-icon'));
    return {
      border: `${style.borderTopWidth} ${style.borderTopStyle} ${style.borderTopColor}`,
      radius: style.borderRadius,
      background: style.backgroundColor,
      padding: style.padding,
      shadow: style.boxShadow,
      copyPadding: copy.padding,
      copyGap: copy.gap,
      titleFont: title.font,
      badge: [
        badge.bottom, badge.right, badge.height,
        badge.minWidth, badge.borderRadius, badge.backgroundColor, badge.fontSize,
      ].join('|'),
    };
  });
  if (hover) {
    await page.mouse.move(2, 2);
    await page.waitForTimeout(200);
  }
  return look;
};
try {
  await page.goto(process.env.TEST_URL || 'http://127.0.0.1:3102');
  await page.getByRole('heading', { name: 'lichtwerk', exact: true }).waitFor();
  assert.equal(await page.locator('html').getAttribute('lang'), 'en');
  await page.getByLabel('Password', { exact: true }).fill('incorrect-test-password');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await page.getByRole('alert').filter({ hasText: 'Incorrect password' }).waitFor();
  await page.getByLabel('Password', { exact: true }).fill(process.env.TEST_PASSWORD || 'test-only-gallery-password');
  await page.getByRole('button', { name: 'Sign in', exact: true }).click();
  await page.getByRole('heading', { name: 'All media' }).waitFor();
  assert.equal(await page.title(), 'lichtwerk');
  assert.equal(await page.getByRole('navigation', { name: 'Tags' }).count(), 0);
  await page.getByRole('button', { name: 'Open direct.jpg' }).locator('img').waitFor();
  const order = await page.locator('.media-card').evaluateAll(cards => cards.map(card => card.getAttribute('aria-label').slice(5)));
  const directIndex = order.indexOf('direct.jpg');
  const direction = directIndex < order.length - 1 ? 1 : -1;
  await page.getByRole('button', { name: /Media source/ }).click();
  await page.getByRole('heading', { name: 'Import', exact: true }).waitFor();
  const previewSettings = page.getByRole('heading', { name: 'Preview encoding' }).locator('..');
  const largePreviews = previewSettings.getByRole('group', { name: 'Large photo previews' });
  await largePreviews.getByLabel('Format').selectOption('avif');
  assert.equal(
    await previewSettings.locator('.preview-settings-actions').evaluate(element => getComputedStyle(element).backgroundColor),
    'rgba(0, 0, 0, 0)'
  );
  await previewSettings.getByRole('button', { name: 'Save preview settings' }).click();
  await previewSettings.getByRole('status').filter({ hasText: 'Preview settings saved' }).waitFor();
  assert.equal(await previewSettings.getByRole('progressbar').count(), 2);
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Media', exact: true }).click();
  await page.getByRole('heading', { name: 'All media' }).waitFor();
  await page.getByRole('button', { name: 'Open direct.jpg' }).locator('img').waitFor();
  const largePreview = page.waitForResponse(response => response.url().endsWith('/large')
    && response.status() === 200 && response.headers()['content-type'] === 'image/avif');
  await page.getByRole('button', { name: 'Open direct.jpg' }).click();
  await largePreview;
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('heading', { name: 'direct', exact: true }).waitFor();
  await dialog.getByRole('button', { name: 'Add tag', exact: true }).click();
  await dialog.getByRole('combobox', { name: 'Add tag', exact: true }).fill('Browser-Test');
  await dialog.getByRole('button', { name: 'Save tag' }).click();
  const browserTag = dialog.getByRole('button', { name: 'Browser-Test', exact: true });
  await browserTag.waitFor();
  await browserTag.hover();
  assert.equal(await browserTag.evaluate(element => getComputedStyle(element).textDecorationLine), 'none');
  await dialog.getByRole('button', { name: 'Remove tag Browser-Test' }).waitFor();
  const viewer = page.getByRole('dialog', { name: 'direct', exact: true });
  await viewer.getByRole('button', { name: 'Photo actions' }).click();
  await viewer.getByRole('button', { name: 'Set as tag thumbnail' }).click();
  const assignment = page.getByRole('dialog', { name: 'Set as tag thumbnail' });
  const tagSelect = assignment.getByRole('combobox');
  await tagSelect.waitFor();
  const choices = await tagSelect.locator('option').allTextContents();
  assert.ok(choices.includes('Browser-Test'));
  assert.ok(choices.includes('Person A'));
  assert.deepEqual(
    await tagSelect.locator('optgroup[label="Person"] option').allTextContents(),
    ['Person A'],
  );
  assert.ok(!choices.includes('Batch existing'));
  await tagSelect.selectOption({ label: 'Browser-Test' });
  const coverResponse = page.waitForResponse(response => response.request().method() === 'POST'
    && new URL(response.url()).searchParams.has('media_id') && response.url().includes('/cover?'));
  await assignment.getByRole('button', { name: 'Save thumbnail' }).click();
  assert.equal((await coverResponse).status(), 200);
  await page.locator('.thumbnail-dialog').waitFor({ state: 'detached' });
  await viewer.waitFor();

  await page.keyboard.press(direction === 1 ? 'ArrowRight' : 'ArrowLeft');
  await dialog.getByRole('heading', { name: order[directIndex + direction].replace(/\.[^.]+$/, ''), exact: true }).waitFor();
  await page.keyboard.press(direction === 1 ? 'ArrowLeft' : 'ArrowRight');
  await viewer.waitFor();
  const checkPortrait = async () => {
    const photo = viewer.getByRole('img', { name: 'direct', exact: true });
    await photo.waitFor();
    await page.waitForFunction(() => document.querySelector('.viewer img')?.naturalWidth > 0);
    assert.deepEqual(await photo.evaluate(image => {
      const area = image.closest('.viewer').getBoundingClientRect();
      const bounds = image.getBoundingClientRect();
      const frame = image.closest('dialog').getBoundingClientRect();
      const close = image.closest('dialog').querySelector('.viewer-close').getBoundingClientRect();
      return {
        portrait: image.naturalHeight > image.naturalWidth,
        fit: getComputedStyle(image).objectFit,
        fullyVisible: bounds.height > 400 && bounds.bottom <= area.bottom + 1 && bounds.top >= area.top - 1,
        equalCloseInsets: Math.abs((close.top - frame.top) - (frame.right - close.right)) < 1,
      };
    }), { portrait: true, fit: 'contain', fullyVisible: true, equalCloseInsets: true });
  };
  await checkPortrait();
  await page.setViewportSize({ width: 390, height: 844 });
  await checkPortrait();
  await page.mouse.click(2, 2);
  await viewer.waitFor({ state: 'hidden' });
  await page.setViewportSize({ width: 1280, height: 900 });
  assert.equal(await page.locator('.gallery-grid').getByRole('button', { name: 'Photo actions' }).count(), 0);
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Tags', exact: true }).click();
  await page.getByRole('heading', { name: 'Tags', exact: true }).waitFor();
  await page.getByRole('searchbox', { name: 'Search tags, people, and albums' }).fill('Browser-Test');
  await page.locator('.directory-card').filter({ hasText: 'Browser-Test' }).click();
  await page.getByRole('heading', { name: 'Browser-Test', exact: true }).waitFor();
  await waitForCards(1);
  await page.getByRole('button', { name: 'Open direct.jpg' }).waitFor();
  assert.equal(await page.getByText(/\d+ items? shown/).count(), 0);
  const library = page.getByRole('navigation', { name: 'Library' });
  await library.getByRole('button', { name: 'Tags', exact: true }).click();
  await page.getByRole('button', { name: 'Create tag', exact: true }).click();
  const tagName = page.getByRole('textbox', { name: 'Tag name or namespace::name', exact: true });
  await tagName.waitFor();
  assert.equal(await tagName.evaluate(input => input === document.activeElement), true);
  await page.getByRole('button', { name: 'Cancel', exact: true }).click();
  await tagName.waitFor({ state: 'hidden' });
  const directorySearch = page.getByRole('searchbox', { name: 'Search tags, people, and albums' });
  await directorySearch.fill('person::Guest person');
  await page.locator('.directory-card').getByText('Guest person', { exact: true }).waitFor();
  await page.getByRole('button', { name: 'General tags', exact: true }).click();
  await page.getByText('No matching entries.', { exact: true }).waitFor();
  await directorySearch.fill('album::Studio');
  await page.getByRole('group', { name: 'Filter tag directory' }).getByRole('button', { name: 'Albums' }).click();
  const directoryAlbum = page.locator('.directory-card').filter({ has: page.getByText('Studio', { exact: true }) })
    .filter({ has: page.locator('[title="Person A/Studio"]') });
  await directoryAlbum.getByRole('img', { name: '4 photos', exact: true }).waitFor();
  await page.route(url => url.pathname === '/api/media' && url.searchParams.has('gallery'), route => {
    const url = new URL(route.request().url());
    url.searchParams.set('limit', '2');
    return route.continue({ url: url.href });
  }, { times: 1 });
  const albumPreviews = page.waitForResponse(response => response.request().method() === 'POST'
    && /^\/api\/albums\/\d+\/previews$/.test(new URL(response.url()).pathname));
  await directoryAlbum.click();
  await page.getByRole('heading', { name: 'Studio', exact: true }).waitFor();
  assert.equal((await albumPreviews).status(), 200);
  await waitForCards(2);
  const albumPhotoCount = page.locator('.heading').getByRole('img', { name: '4 photos', exact: true });
  assert.equal((await albumPhotoCount.innerText()).trim(), '4');
  await page.getByRole('button', { name: 'Load more', exact: true }).click();
  await waitForCards(4);
  assert.equal((await albumPhotoCount.innerText()).trim(), '4');
  // Album links are shareable through their concrete album id and survive a reload.
  assert.match(new URL(page.url()).pathname, /^\/albums\/\d+$/);
  await page.reload();
  await page.getByRole('heading', { name: 'Studio', exact: true }).waitFor();
  await waitForCards(4);
  const sortBy = page.getByRole('combobox', { name: 'Sort by', exact: true });
  await sortBy.selectOption('name_asc');
  await page.waitForFunction(() => document.querySelector('.media-card strong')?.textContent === '001');
  assert.equal(new URL(page.url()).searchParams.get('sort'), 'name_asc');
  await library.getByRole('button', { name: 'Albums', exact: true }).click();
  await sortBy.selectOption('name_asc');
  await page.waitForFunction(() => document.querySelector('.media-card strong')?.textContent === 'clip');
  await page.route(url => url.pathname === '/api/tags' && url.searchParams.get('scope') === 'person', route => {
    const url = new URL(route.request().url());
    url.searchParams.set('limit', '2');
    return route.continue({ url: url.href });
  });
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'People' }).click();
  await page.getByRole('button', { name: 'Person A', exact: false }).first().waitFor();
  const firstPerson = await page.locator('.person-grid strong').first().textContent();
  await sortBy.selectOption('name_desc');
  await page.waitForFunction(() => document.querySelector('.person-grid strong')?.textContent === 'Person B');
  await sortBy.selectOption('default');
  await page.waitForFunction(name => document.querySelector('.person-grid strong')?.textContent === name, firstPerson);
  await page.getByRole('button', { name: 'Load more', exact: true }).click();
  const personCard = page.getByRole('button', { name: /Person B/ });
  for (const [label, count] of [['2 albums', '2'], ['1 video', '1'], ['1 photo', '1']]) {
    const stat = personCard.getByRole('img', { name: label, exact: true });
    assert.equal((await stat.innerText()).trim(), count);
    assert.equal(await stat.locator('svg').count(), 1);
  }
  const initials = page.getByRole('group', { name: 'Filter people by first letter' });
  await initials.getByRole('button', { name: 'G', exact: true }).click();
  await page.getByRole('button', { name: /Guest person/ }).waitFor();
  assert.equal(await personCard.count(), 0);
  await initials.getByRole('button', { name: 'P', exact: true }).click();
  await personCard.waitFor();
  assert.equal(await page.getByRole('button', { name: /Guest person/ }).count(), 0);
  // Returning from a profile with browser history restores the letter filter and scroll position.
  const peopleScroll = await page.addStyleTag({ content: '.content { min-height: 1800px; }' });
  await page.evaluate(() => window.scrollTo(0, 400));
  await personCard.evaluate(card => card.click());
  await page.getByRole('heading', { name: 'Person B', exact: true }).waitFor();
  await page.goBack();
  await page.getByRole('heading', { name: 'People', exact: true }).waitFor();
  assert.equal(await initials.getByRole('button', { name: 'P', exact: true }).getAttribute('aria-pressed'), 'true');
  await page.waitForFunction(() => window.scrollY === 400);
  await peopleScroll.evaluate(style => style.remove());
  await personCard.click();
  const albumCard = page.getByRole('button', { name: /^Open Studio\b.*Person A\/Studio/ });
  await albumCard.getByRole('img', { name: '4 photos', exact: true }).waitFor();
  assert.equal(await page.getByText(/\d+ albums? shown/).count(), 0);
  assert.equal((await albumCard.getByRole('img', { name: '4 photos', exact: true }).innerText()).trim(), '4');
  await albumCard.locator('.card-image img').waitFor();
  assert.deepEqual(await albumCard.evaluate(card => {
    const photo = card.querySelector('.card-image img');
    const copy = card.querySelector('.card-copy').getBoundingClientRect();
    return {
      fit: getComputedStyle(photo).objectFit,
      photoOverlapsText: photo.getBoundingClientRect().bottom > copy.top + 1,
      showsSourcePath: card.querySelector('.card-copy').textContent.includes('Person A/Studio'),
    };
  }), { fit: 'cover', photoOverlapsText: false, showsSourcePath: false });
  assert.equal(await albumCard.locator('.site-name').innerText(), 'Studio site');
  assert.equal(await albumCard.locator('.site-name svg.lucide-globe').count(), 1);
  assert.equal(await albumCard.locator('.site-name').evaluate(element => getComputedStyle(element).backgroundColor), 'rgba(0, 0, 0, 0)');
  assert.equal(await albumCard.evaluate(card => {
    const title = card.querySelector('.card-copy strong').getBoundingClientRect();
    const site = card.querySelector('.site-name').getBoundingClientRect();
    return site.top >= title.bottom;
  }), true);
  assert.equal(await albumCard.locator('.image-icon svg.lucide-images').count(), 1);
  assert.equal(await albumCard.getByRole('img', { name: '4 photos', exact: true }).locator('svg.lucide-images').count(), 1);
  const albumCardLook = await cardLook(albumCard);
  const albumCardHoverLook = await cardLook(albumCard, true);
  const albumVideo = page.getByRole('button', { name: 'Open clip.mp4', exact: true });
  const duration = albumVideo.getByRole('img', { name: 'Video duration 0:02', exact: true });
  await duration.waitFor();
  assert.equal((await duration.innerText()).trim(), '0:02');
  assert.equal(await duration.locator('svg.lucide-circle-play').count(), 1);
  assert.equal(await albumVideo.locator('.image-icon svg.lucide-circle-play').count(), 1);
  await albumVideo.click();
  await dialog.getByRole('heading', { name: 'clip', exact: true }).waitFor();
  await dialog.locator('video').waitFor();
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  // Returning from an album restores the profile's scroll position.
  const profileScroll = await page.addStyleTag({ content: '.content { min-height: 1800px; }' });
  await page.evaluate(() => window.scrollTo(0, 300));
  await albumCard.evaluate(card => card.click());
  await page.getByRole('heading', { name: 'Studio' }).waitFor();
  await albumPhotoCount.waitFor();
  await page.getByRole('button', { name: 'Open album.jpg', exact: true })
    .locator('.card-copy').getByText('album', { exact: true }).waitFor();
  const albumPhotoCard = page.getByRole('button', { name: 'Open album.jpg', exact: true });
  assert.equal((await albumPhotoCard.locator('.card-copy').innerText()).trim(), 'album');
  assert.equal(await albumPhotoCard.locator('.card-image .image-icon svg.lucide-image').count(), 1);
  assert.equal(await albumPhotoCard.locator('.image-icon .icon-count').count(), 0);
  assert.deepEqual(await cardLook(albumPhotoCard), albumCardLook);
  assert.deepEqual(await cardLook(albumPhotoCard, true), albumCardHoverLook);
  assert.equal(await page.getByRole('button', { name: 'Reorder media', exact: true }).count(), 0);
  await page.getByRole('button', { name: 'Assignments' }).click();
  await dialog.getByRole('button', { name: 'Remove Person B assignment' }).waitFor();
  await dialog.getByRole('button', { name: 'Close' }).click();
  const header = page.getByRole('banner');
  assert.equal(await header.locator('.back').count(), 0);
  await page.setViewportSize({ width: 320, height: 720 });
  assert.equal(await header.evaluate(element => element.scrollWidth <= element.clientWidth), true);
  await page.goBack();
  await page.getByRole('heading', { name: 'Person B', exact: true }).waitFor();
  await page.waitForFunction(() => window.scrollY === 300);
  await profileScroll.evaluate(style => style.remove());
  await page.setViewportSize({ width: 1280, height: 900 });
  await library.getByRole('button', { name: 'Sites', exact: true }).click();
  await page.getByRole('heading', { name: 'Sites', exact: true }).waitFor();
  const studioSite = page.locator('.person-grid button').filter({ hasText: 'Studio site' });
  await studioSite.getByRole('img', { name: '1 album', exact: true }).waitFor();
  await page.getByRole('button', { name: /Empty site/ }).getByRole('img', { name: '0 albums', exact: true }).waitFor();
  await studioSite.click();
  await page.getByRole('heading', { name: 'Studio site', exact: true }).waitFor();
  assert.equal(await library.getByRole('button', { name: 'Sites', exact: true }).getAttribute('aria-current'), 'page');
  const siteAlbumCard = page.getByRole('button', { name: /Open Studio/ });
  await siteAlbumCard.getByRole('img', { name: '4 photos', exact: true }).waitFor();
  assert.equal(await page.locator('.gallery-grid').getByRole('button', { name: 'Open album.jpg', exact: true }).count(), 0);
  await siteAlbumCard.click();
  await page.getByRole('heading', { name: 'Studio', exact: true }).waitFor();
  assert.match(new URL(page.url()).pathname, /^\/albums\/\d+$/);
  assert.equal(await library.getByRole('button', { name: 'Albums', exact: true }).getAttribute('aria-current'), 'page');
  assert.equal(await library.getByRole('button', { name: 'Sites', exact: true }).getAttribute('aria-current'), null);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole('button', { name: 'Open menu' }).click();
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Media', exact: true }).click();
  await page.mouse.move(2, 2);
  const videoCard = page.getByRole('button', { name: 'Open clip.mp4' });
  assert.equal((await videoCard.locator('.card-copy').innerText()).trim(), 'clip');
  const videoThumbnail = videoCard.locator('.video-thumbnail');
  const firstFrame = videoThumbnail.locator('.video-frame.visible [data-variant="video-start"] img');
  await firstFrame.waitFor();
  const mediaDuration = videoCard.getByRole('img', { name: 'Video duration 0:02', exact: true });
  await mediaDuration.waitFor();
  assert.equal((await mediaDuration.innerText()).trim(), '0:02');
  assert.equal(await mediaDuration.locator('svg.lucide-circle-play').count(), 1);
  assert.deepEqual(await cardLook(videoCard), albumCardLook);
  assert.equal(await videoThumbnail.locator('[data-variant="video-middle"], [data-variant="video-end"]').count(), 0);
  await videoThumbnail.hover();
  await videoThumbnail.locator('.video-frame.visible [data-variant="video-middle"] img').waitFor();
  await videoThumbnail.locator('.video-frame.visible [data-variant="video-end"] img').waitFor();
  await firstFrame.waitFor();
  await videoThumbnail.locator('.video-frame.visible [data-variant="video-middle"] img').waitFor();
  await page.mouse.move(2, 2);
  await firstFrame.waitFor();
  await page.getByRole('button', { name: 'Open clip.mp4' }).click();
  await dialog.locator('video').waitFor();
  assert.equal(await dialog.locator('video').evaluate(video => Boolean(video.currentSrc) || Boolean(video.src)), true);
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 1280, height: 900 });
  await library.getByRole('button', { name: 'People', exact: true }).click();
  await page.getByRole('heading', { name: 'People', exact: true }).waitFor();
  const peopleSearch = page.getByRole('searchbox', { name: 'Search people' });
  await peopleSearch.fill('Person A');
  const personACard = page.locator('.person-grid button').filter({ hasText: 'Person A' });
  await personACard.waitFor();
  await personACard.click();
  await page.getByRole('heading', { name: 'Person A', exact: true }).waitFor();
  await page.locator('.profile-tabs').getByRole('button', { name: 'Media', exact: true }).click();
  const personPhotoCard = page.getByRole('button', { name: 'Open direct.jpg', exact: true });
  await personPhotoCard.locator('.card-image img').waitFor();
  assert.equal(await personPhotoCard.locator('.card-image .image-icon svg.lucide-image').count(), 1);
  assert.equal(await personPhotoCard.locator('.image-icon .icon-count').count(), 0);
  assert.equal((await personPhotoCard.locator('.card-copy').innerText()).trim(), 'direct');
  assert.deepEqual(await cardLook(personPhotoCard), albumCardLook);
  assert.deepEqual(await cardLook(personPhotoCard, true), albumCardHoverLook);
  await personPhotoCard.click();
  await dialog.getByRole('heading', { name: 'direct', exact: true }).waitFor();
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  await library.getByRole('button', { name: 'People', exact: true }).click();
  await page.getByRole('heading', { name: 'People', exact: true }).waitFor();
  await peopleSearch.fill('Person B');
  const personBCard = page.locator('.person-grid button').filter({ hasText: 'Person B' });
  await personBCard.waitFor();
  await personBCard.click();
  await page.getByRole('heading', { name: 'Person B', exact: true }).waitFor();
  await page.locator('.profile-tabs').getByRole('button', { name: 'Media', exact: true }).click();
  const personVideoCard = page.getByRole('button', { name: 'Open clip.mp4', exact: true });
  await personVideoCard.locator('.video-thumbnail').waitFor();
  const personDuration = personVideoCard.getByRole('img', { name: 'Video duration 0:02', exact: true });
  await personDuration.waitFor();
  assert.equal((await personVideoCard.locator('.card-copy').innerText()).trim(), 'clip');
  assert.equal(await personDuration.locator('svg.lucide-circle-play').count(), 1);
  assert.deepEqual(await cardLook(personVideoCard), albumCardLook);
  await personVideoCard.click();
  await dialog.locator('video').waitFor();
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  await library.getByRole('button', { name: 'Tags', exact: true }).click();
  await page.getByRole('heading', { name: 'Tags', exact: true }).waitFor();
  const reviewResponse = page.waitForResponse(response => {
    const url = new URL(response.url());
    return url.pathname === '/api/tags' && url.searchParams.get('q') === 'theme::Library review';
  });
  await page.getByRole('searchbox', { name: 'Search tags, people, and albums' }).fill('theme::Library review');
  await reviewResponse;
  const reviewCard = page.locator('.directory-card').filter({ hasText: 'Library review' });
  const hasTagFixture = await reviewCard.count();
  if (hasTagFixture) {
    await reviewCard.click();
    await page.getByRole('heading', { name: 'Library review', exact: true }).waitFor();
    await page.getByText('Notes for this collection', { exact: true }).waitFor();
    const tagDetails = url => /^\/api\/tags\/\d+$/.test(url.pathname);
    let releaseDescription;
    const pendingDescription = new Promise(resolve => { releaseDescription = resolve; });
    const delayDescription = async route => {
      if (route.request().method() === 'GET') await pendingDescription;
      await route.continue();
    };
    // Intercept only the initial GET. Let Playwright remove the handler after it is handled.
    await page.route(tagDetails, delayDescription, { times: 1 });
    const requested = page.waitForRequest(request => request.method() === 'GET' && tagDetails(new URL(request.url())));
    const description = dialog.getByLabel('Description', { exact: true });
    const saveDescription = dialog.getByRole('button', { name: 'Save description' });
    try {
      await page.getByRole('button', { name: 'Edit tag' }).click();
      await requested;
      await description.waitFor();
      assert.equal(await description.isDisabled(), true);
      assert.equal(await saveDescription.isDisabled(), true);
    } finally {
      releaseDescription();
    }
    await page.waitForFunction(() => document.getElementById('tag-description')?.value === 'Notes for this collection');
    await description.fill('Updated from Chromium');
    const descriptionSaved = page.waitForResponse(response => response.request().method() === 'POST' && tagDetails(new URL(response.url())));
    await saveDescription.click();
    const descriptionResponse = await descriptionSaved;
    assert.equal(descriptionResponse.status(), 200);
    assert.equal((await descriptionResponse.json()).description, 'Updated from Chromium');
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
  await page.route(url => url.pathname === '/api/media', route => {
    const url = new URL(route.request().url());
    url.searchParams.set('limit', '2');
    return route.continue({ url: url.href });
  });
  await page.getByRole('navigation', { name: 'Library' }).getByRole('button', { name: 'Media', exact: true }).click();
  await page.getByRole('heading', { name: 'All media', exact: true }).waitFor();
  await sortBy.selectOption('name_desc');
  await waitForCards(2);
  await page.getByRole('button', { name: 'Select media', exact: true }).click();
  const cards = page.locator('.media-card');
  await cards.first().click();
  await page.getByText('1 item selected', { exact: true }).waitFor();
  await page.getByRole('button', { name: 'Load more', exact: true }).click();
  await waitForCards(4);
  await cards.nth(2).click({ modifiers: ['Shift'] });
  await page.getByText('3 items selected', { exact: true }).waitFor();
  await page.getByRole('button', { name: 'Tag selected media' }).click();
  await dialog.getByLabel('Search existing tags').fill('Batch existing');
  await dialog.getByRole('checkbox', { name: 'Batch existing', exact: true }).check();
  await dialog.getByLabel('Create a tag', { exact: true }).fill('Browser bulk');
  await dialog.getByRole('button', { name: 'Add tags', exact: true }).click();
  await page.getByRole('status').filter({ hasText: '6 tag assignments updated' }).waitFor();
  await waitForCards(2);
  await page.getByRole('button', { name: 'Select all loaded' }).click();
  await page.getByText('2 items selected', { exact: true }).waitFor();
  await page.getByRole('button', { name: 'Tag selected media' }).click();
  await dialog.getByRole('checkbox', { name: 'Browser bulk', exact: true }).check();
  await dialog.getByRole('button', { name: 'Remove tags', exact: true }).click();
  await page.getByRole('status').filter({ hasText: '2 tag assignments updated' }).waitFor();
  await page.getByRole('button', { name: 'Done selecting' }).click();
  await waitForCards(2);
  await cards.nth(1).click();
  await page.keyboard.press('ArrowRight');
  await page.waitForFunction(() => document.querySelector('.media-viewer h2')?.textContent
    === document.querySelectorAll('.media-card')[2]?.getAttribute('aria-label')?.slice(5).replace(/\.[^.]+$/, ''));
  await page.keyboard.press('Escape');
  await dialog.waitFor({ state: 'hidden' });
  console.log('Chromium: assigned-tag thumbnails, portrait layout, backdrop, and keyboard navigation across pages passed');
  console.log('Chromium: tag directory search, scopes, tag creation form, and people pagination passed');
  assert.deepEqual(issues, []);
  console.log('Chromium: range selection across pages and batch tag addition and removal passed');
  console.log('Chromium: login, thumbnails, tags, concrete album links, dialogs, mobile navigation, and video playback passed');
} finally {
  await browser.close();
}
