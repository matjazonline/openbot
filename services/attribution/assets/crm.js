"use strict";
// Tag controls on the profile page (gate B2 H2). They are rendered only for users with
// links:manage; the server enforces the same permission and checks the CSRF token.
const form = document.querySelector(".crm-tag-add");
if (form) {
  const status = document.getElementById("crm-status");
  const change = async (method, tag) => {
    const response = await fetch("/v1/profiles/" + encodeURIComponent(form.dataset.profile) + "/tags/" + encodeURIComponent(tag), {
      method, headers: {"X-Company-ID": form.dataset.company, "X-CSRF-Token": form.dataset.csrf}
    });
    if (!response.ok) throw new Error("The tag change failed (" + response.status + "). Nothing was changed.");
  };
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const tag = form.elements.tag.value.trim();
    if (!tag) return;
    try { await change("PUT", tag); location.reload(); }
    catch (error) { status.textContent = error.message; }
  });
  for (const button of document.querySelectorAll(".crm-tag-remove")) {
    button.addEventListener("click", async () => {
      button.disabled = true;
      try { await change("DELETE", button.dataset.tag); location.reload(); }
      catch (error) { status.textContent = error.message; button.disabled = false; }
    });
  }
}
