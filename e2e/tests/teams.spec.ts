// Offices: an owner invites an agent by email, the agent joins and works in
// the office table, and can switch back to their own office.
import { test, expect } from './fixtures';
import { freshEmail, signIn, submitCode, addListing, inviteLinkFor, expectNoSidewaysScroll } from './helpers';

test('an owner invites an agent who joins the office table and can switch offices', async ({ page, newPerson }) => {
  const ownerEmail = freshEmail('owner');
  const agentEmail = freshEmail('agent');

  // The owner starts with a listing in their own office.
  await signIn(page, ownerEmail);
  await addListing(page, { 'نوع العرض': 'شقة للإيجار', 'الموقع': 'حي الياسمين' });

  await page.goto('/team');
  await expect(page.getByRole('heading', { name: 'دعوة وسيط' })).toBeVisible();
  await expectNoSidewaysScroll(page);
  await page.getByLabel('بريد الوسيط').fill(agentEmail);
  await page.getByRole('button', { name: 'إرسال الدعوة' }).click();
  await expect(page.getByRole('status')).toContainText(agentEmail);
  await expect(page.getByRole('heading', { name: 'دعوات بانتظار القبول' })).toBeVisible();
  await expect(page.locator('.team-list').last()).toContainText(agentEmail);

  // The agent opens the emailed link signed out, signs in, and accepts.
  const link = new URL(await inviteLinkFor(agentEmail));
  const agent = await newPerson();
  await agent.goto(link.pathname);
  await expect(agent).toHaveURL(/\/login$/);
  await submitCode(agent, agentEmail);
  await expect(agent.getByRole('heading', { name: /دعوة للانضمام إلى/ })).toBeVisible();
  await agent.getByRole('button', { name: 'قبول الدعوة' }).click();

  // Now in the office: the owner's listing is in their table.
  await expect(agent.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  await expect(agent.locator('#rows')).toContainText('حي الياسمين');

  // The team page shows both offices and lets the agent go back to their own.
  await agent.goto('/team');
  await expect(agent.getByText('أنت وسيط في هذا المكتب')).toBeVisible();
  await expect(agent.getByRole('heading', { name: 'مكاتبك' })).toBeVisible();
  await agent.getByRole('button', { name: 'انتقل إليه' }).click();
  await expect(agent.getByRole('heading', { name: 'جدول العروض' })).toBeVisible();
  await expect(agent.locator('#rows')).not.toContainText('حي الياسمين');

  // The owner sees the agent as a member, no longer a pending invite.
  await page.goto('/team'); // not reload(): that would re-post the invite form
  await expect(page.getByRole('heading', { name: 'دعوات بانتظار القبول' })).toHaveCount(0);
  await expect(page.locator('.team-row', { hasText: agentEmail })).toContainText('وسيط');
});

test.describe('an invite link in the wrong hands', () => {
  // Accepting with the wrong account re-renders the invite with a 422.
  test.use({ allowedConsoleErrors: [/status of 422/] });

  test('only works for the email it was sent to', async ({ page, newPerson }) => {
    const ownerEmail = freshEmail('owner');
    const agentEmail = freshEmail('agent');
    const otherEmail = freshEmail('other');

    await signIn(page, ownerEmail);
    await page.goto('/team');
    await page.getByLabel('بريد الوسيط').fill(agentEmail);
    await page.getByRole('button', { name: 'إرسال الدعوة' }).click();
    await expect(page.getByRole('status')).toContainText(agentEmail);

    // Someone else who got hold of the link sees who it is for and can't join.
    const link = new URL(await inviteLinkFor(agentEmail));
    const other = await newPerson();
    await other.goto(link.pathname);
    await submitCode(other, otherEmail);
    await expect(other.getByText(agentEmail)).toBeVisible();
    await other.getByRole('button', { name: 'قبول الدعوة' }).click();
    await expect(other.getByRole('alert')).toContainText('مرسلة إلى بريد آخر');
    await other.goto('/team');
    await expect(other.getByText('أنت وسيط في هذا المكتب')).toHaveCount(0);

    // The owner still sees the invite waiting.
    await page.goto('/team');
    await expect(page.locator('.team-list').last()).toContainText(agentEmail);
  });
});
