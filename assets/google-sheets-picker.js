// Google Picker client for owner-side Google Sheets file selection.
// Uses Google Identity Services (GIS) for a short-lived browser-only drive.file token
// with include_granted_scopes: false so Gmail/Calendar scopes are never merged.
// Vault tokens and OAuth client secrets never leave the OpenBot server.
(() => {
  const DRIVE_FILE_SCOPE = "https://www.googleapis.com/auth/drive.file";
  const ALLOWED_SCOPES = new Set([
    DRIVE_FILE_SCOPE,
    "openid",
    "email",
    "https://www.googleapis.com/auth/userinfo.email",
  ]);

  const root = document.getElementById("google-sheets-picker-root");
  if (!root) return;

  const statusEl = document.getElementById("sheets-picker-status");

  function setStatus(message) {
    if (statusEl) {
      statusEl.textContent = message;
    }
  }

  root.querySelectorAll("[data-copy-text]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const text = btn.getAttribute("data-copy-text") || "";
      if (!text || !navigator.clipboard) return;
      navigator.clipboard.writeText(text).then(
        () => setStatus("Copied spreadsheet mapping to clipboard."),
        () => setStatus("Clipboard copy was blocked by the browser.")
      );
    });
  });

  const launchBtn = document.getElementById("sheets-picker-launch");
  const form = document.getElementById("sheets-picker-verify-form");
  const idsInput = document.getElementById("sheets-picker-ids");
  if (!launchBtn || !form || !idsInput) return;

  const appId = root.dataset.appId || "";
  const apiKey = root.dataset.apiKey || "";
  const clientId = root.dataset.clientId || "";
  const loginHint = root.dataset.loginHint || "";

  let pickerApiLoaded = false;

  function hasOnlyAllowedScopes(tokenResponse) {
    if (!window.google || !window.google.accounts || !window.google.accounts.oauth2) {
      return false;
    }
    if (!window.google.accounts.oauth2.hasGrantedAllScopes(tokenResponse, DRIVE_FILE_SCOPE)) {
      return false;
    }
    if (typeof tokenResponse.scope === "string" && tokenResponse.scope.trim() !== "") {
      const granted = tokenResponse.scope.trim().split(/\s+/);
      for (const scope of granted) {
        if (!ALLOWED_SCOPES.has(scope)) {
          return false;
        }
      }
    }
    return true;
  }

  function openPicker(accessToken) {
    const view = new window.google.picker.DocsView(window.google.picker.ViewId.SPREADSHEETS)
      .setMimeTypes("application/vnd.google-apps.spreadsheet")
      .setIncludeFolders(true)
      .setSelectFolderEnabled(false);

    const picker = new window.google.picker.PickerBuilder()
      .addView(view)
      .enableFeature(window.google.picker.Feature.MULTISELECT_ENABLED)
      .setAppId(appId)
      .setDeveloperKey(apiKey)
      .setOAuthToken(accessToken)
      .setOrigin(window.location.protocol + "//" + window.location.host)
      .setCallback((data) => {
        if (!data || !data.action) return;
        if (data.action === window.google.picker.Action.CANCEL) {
          setStatus("Selection cancelled. No spreadsheets were changed.");
          return;
        }
        if (data.action === window.google.picker.Action.PICKED) {
          const docs = Array.isArray(data.docs) ? data.docs : [];
          const ids = docs
            .map((doc) => (doc && typeof doc.id === "string" ? doc.id.trim() : ""))
            .filter((id) => id.length > 0);
          if (ids.length === 0) {
            setStatus("No spreadsheet IDs were returned by Google Picker.");
            return;
          }
          idsInput.value = ids.join("\n");
          setStatus("Verifying selected spreadsheet(s) through your Google Sheets connection...");
          form.submit();
        }
      })
      .build();

    picker.setVisible(true);
  }

  function ensurePickerApi(onReady) {
    if (pickerApiLoaded && window.google && window.google.picker) {
      onReady();
      return;
    }
    if (!window.gapi) {
      setStatus("Google Picker script has not loaded yet. Wait a moment and try again.");
      return;
    }
    window.gapi.load("picker", {
      callback: () => {
        pickerApiLoaded = true;
        onReady();
      },
      onerror: () => {
        setStatus("Could not load the Google Picker library.");
      },
    });
  }

  launchBtn.addEventListener("click", () => {
    if (!appId || !apiKey || !clientId) {
      setStatus("Google Picker is not configured in this deployment.");
      return;
    }
    if (!window.google || !window.google.accounts || !window.google.accounts.oauth2) {
      setStatus("Google Identity Services has not loaded yet. Wait a moment and try again.");
      return;
    }
    setStatus("Requesting short-lived Google Picker authorization...");
    const tokenClient = window.google.accounts.oauth2.initTokenClient({
      client_id: clientId,
      scope: DRIVE_FILE_SCOPE,
      hint: loginHint,
      prompt: "",
      include_granted_scopes: false,
      callback: (tokenResponse) => {
        if (!tokenResponse || tokenResponse.error) {
          setStatus("Google Picker authorization was cancelled or denied.");
          return;
        }
        if (!tokenResponse.access_token || !hasOnlyAllowedScopes(tokenResponse)) {
          setStatus(
            "Google did not grant the exact drive.file permission required for Picker selection."
          );
          return;
        }
        ensurePickerApi(() => openPicker(tokenResponse.access_token));
      },
      error_callback: () => {
        setStatus("Google Picker authorization popup was closed before completing.");
      },
    });
    tokenClient.requestAccessToken();
  });
})();
