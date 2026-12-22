import { expect, type Page } from '@playwright/test';

export async function inspectQueued(page: Page): Promise<void> {
  await page.evaluate(() => new Promise<void>(resolve => requestAnimationFrame(() => resolve())));
  await expect(page.getByRole('button', { name: 'Cancel', exact: true })).toBeHidden();
  await expect(page.getByRole('button', { name: 'Choose files', exact: false })).toBeEnabled();
  while (await page.getByRole('button', { name: 'Inspect case', exact: true }).count()) {
    const inspect = page.getByRole('button', { name: 'Inspect case', exact: true }).first();
    const article = inspect.locator('xpath=ancestor::article');
    await inspect.click();
    // The file picker can be enabled while inspection is still running. Wait
    // for this case's terminal inspection state before starting the next one.
    await expect(article.getByText(/^(Ready to convert|Couldn't convert)$/)).toBeVisible();
  }
  await expect(page.getByRole('button', { name: 'Choose files', exact: false })).toBeEnabled();
}
