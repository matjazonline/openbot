// Append to the R2 browser fixture harness in scripts/tests/meetings-browser.mjs (lines 1-262).
test("calendar submit uses the live visibility after restoration without a change event", async t => {
  const { page, base, calls } = await start(t, { calendar: true });
  await page.goto(base + "/ui/meetings?company_id=" + ids.company + "&channel_id=" + ids.desk);
  await page.locator("summary", { hasText: "Calendar Auto-Join" }).click();
  const form = page.locator("[data-meeting-calendar] form");
  await form.getByLabel("Connected calendar").selectOption(ids.desk);
  await form.getByRole("button", { name: "Show upcoming meetings" }).click();
  const choice = form.getByRole("checkbox", { name: /^Recurring series/ });
  await choice.check();
  const visibility = form.getByLabel("Visibility");
  await expect(visibility).toHaveValue(ids.desk);
  await visibility.evaluate(control => { control.selectedIndex = 0; });
  await expect(visibility).toHaveValue("");
  await form.getByRole("checkbox", { name: /confirm recording consent/ }).check();
  await form.getByRole("button", { name: "Save Auto-Join" }).click();
  await expect(form.getByRole("status")).toHaveText("Auto-Join saved.");
  const body = JSON.parse(calls.find(([, path]) => path.endsWith("/calendar-rules"))[3]);
  console.log("visible option", await visibility.evaluate(c => c.selectedOptions[0].textContent), "saved channel matches Desk", body.target.channel_id === ids.desk);
  assert.equal(body.target.channel_id, null);
});
