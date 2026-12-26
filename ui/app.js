/* Barlo Client frontend — plain JS, no build step. */

const tauri = window.__TAURI__ || null;
const invokeRaw = tauri && tauri.core && tauri.core.invoke ? tauri.core.invoke.bind(tauri.core) : null;

async function invoke(cmd, args) {
  if (!invokeRaw) {
    throw new Error("This page is meant to run inside the Barlo desktop app.");
  }
  return await invokeRaw(cmd, args || {});
}

const S = {
  info: null,
  dashboard: null,
  state: null,
  recommendation: null,
  recKey: null,
  recHandKey: null,
  recJokerKey: null,
  recFlash: false,
  playMode: "ask",
  autoplay: {
    mode: "ask",
    auto: false,
    auto_running: false,
    status: "idle",
    message: null,
    busy: false,
    in_flight: false,
    can_act: false,
    last_action: null,
    last_error: null,
    action_count: 0,
    auto_delay_ms: 1200,
    start_new_runs: false,
    goes_into_endless: false,
    history: [],
  },
  historyOpen: false,
  autoDelayEditing: false,
  devTrace: { enabled: false, path: null },
  hideLovelyConsole: true,
  lovelyConsoleNotice: null,
  aiRunsCount: false,
  autoSettingsOpen: false,
  modelMenuOpen: false,
  deferRenderForAsk: false,
  jokerSeenContext: null,
  jokerSeenOrders: new Set(),
  tab: "play",
  logs: null,
  downloads: {},
  appUpdateProgress: null,
  busy: {},
  installReport: null,
  manualPath: "",
  modConfig: { enabled: true, poll_ms: 200 },
  autoAsk: (() => {
    try {
      return localStorage.getItem("barlo-auto-ask") === "1";
    } catch (_) {
      return false;
    }
  })(),
  preview: (() => {
    try {
      return localStorage.getItem("barlo-preview") !== "0";
    } catch (_) {
      return true;
    }
  })(),
  lastAutoKey: null,
  autoAskRetry: false,
  showPerDeck: false,
  modelInfo: null,
  sidebarCollapsed: (() => {
    try {
      return localStorage.getItem("barlo-sidebar-collapsed") === "1";
    } catch (_) {
      return false;
    }
  })(),
  lastSig: "",
  toasts: [],
  nextToastId: 1,
  noticesShown: {},
};

function esc(v) {
  if (v === null || v === undefined) return "";
  return String(v)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function fmtBytes(n) {
  if (n === null || n === undefined) return "—";
  if (n >= 1024 ** 3) return (n / 1024 ** 3).toFixed(2) + " GB";
  if (n >= 1024 ** 2) return (n / 1024 ** 2).toFixed(1) + " MB";
  if (n >= 1024) return (n / 1024).toFixed(0) + " KB";
  return n + " B";
}

function shortRev(rev) {
  return rev ? String(rev).slice(0, 8) : "";
}

function fmtDate(secs) {
  if (!secs) return "";
  try {
    return new Date(secs * 1000).toLocaleDateString();
  } catch (_) {
    return "";
  }
}

function stateKey(st) {
  if (!st) return null;
  if (st.fingerprint) return st.fingerprint;
  if (st.seq === null || st.seq === undefined) return null;
  return `${st.seq}:${st.ts}`;
}

// Fingerprint for deciding whether inference is needed. Ignores the order of
// cards in hand (rearranging them does not change the decision problem). The
// backend supplies `decision_fingerprint`; the summary fallback keeps tests and
// older state payloads working.
function decisionKey(st) {
  if (!st) return null;
  if (st.decision_fingerprint) return st.decision_fingerprint;
  if (!st.summary) return stateKey(st);
  try {
    const summary = Object.assign({}, st.summary);
    const forced = new Set(summary.forced || []);
    const hand = (summary.hand || []).map((c, i) =>
      JSON.stringify([
        c.kind, c.center, c.label, c.face_down ? 1 : 0, c.debuff ? 1 : 0,
        c.edition, c.seal, c.enhancement, c.detail || "", c.rank || "", c.suit || "",
        forced.has(i) ? 1 : 0,
      ])
    );
    hand.sort();
    const jokers = (summary.jokers || []).map((c) =>
      JSON.stringify([
        c.kind, c.center, c.label, c.face_down ? 1 : 0, c.debuff ? 1 : 0,
        c.edition, c.seal, c.enhancement, c.detail || "",
      ])
    );
    jokers.sort();
    summary.hand = hand;
    summary.jokers = jokers;
    summary.forced = [];
    delete summary.highlighted;
    return JSON.stringify(summary);
  } catch (_) {
    return stateKey(st);
  }
}

function cardOrderKey(c) {
  if (!c) return "";
  return [c.kind, c.center, c.label, c.face_down ? 1 : 0, c.debuff ? 1 : 0, c.edition || "", c.seal || "", c.enhancement || "", c.detail || ""].join("|");
}

function handOrderKey(st) {
  const s = st && st.summary;
  return s ? (s.hand || []).map(cardOrderKey).join(">") : "";
}

function jokerOrderKey(st) {
  const s = st && st.summary;
  return s ? (s.jokers || []).map(cardOrderKey).join(">") : "";
}

function jokerLabelOrder(jokers) {
  return (jokers || []).map((c) => c.label || "").join(">");
}

function jokerOrderContext(summary) {
  if (!summary) return "";
  const phase = summary.phase || "";
  const group = phase === "shop" || phase.endsWith("_pack") ? "shop" : "blind";
  return `${group}:${summary.ante}:${summary.round}`;
}

function updateJokerSeenMemory(st) {
  const summary = st && st.summary;
  if (!summary || !summary.jokers || !summary.jokers.length) return;
  const ctx = jokerOrderContext(summary);
  if (S.jokerSeenContext !== ctx) {
    S.jokerSeenContext = ctx;
    S.jokerSeenOrders = new Set();
  }
  S.jokerSeenOrders.add(jokerLabelOrder(summary.jokers));
}

function fmtTime(ts) {
  if (!ts) return "";
  try {
    return new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  } catch {
    return "";
  }
}

function phaseName(p) {
  const map = {
    selecting_hand: "Choosing cards",
    shop: "Shop",
    blind_select: "Blind select",
    round_eval: "Round payout",
    tarot_pack: "Arcana pack",
    planet_pack: "Celestial pack",
    spectral_pack: "Spectral pack",
    standard_pack: "Standard pack",
    buffoon_pack: "Buffoon pack",
    win_screen: "Run won",
    game_over: "Game over",
  };
  return map[p] || p || "Unknown";
}

function metaStateText(summary) {
  const phase = summary.phase || "";
  const blind = String(summary.blind || "").trim();
  const lower = blind.toLowerCase();
  if (phase === "shop") return "In shop";
  if (phase === "blind_select") return blind ? `Selecting blind (${blind})` : "Selecting blind";
  if (phase === "round_eval") return "Round complete";
  if (phase === "win_screen") return "Run won";
  if (phase === "game_over") return "Game over";
  if (phase === "tarot_pack") return "In Arcana pack";
  if (phase === "planet_pack") return "In Celestial pack";
  if (phase === "spectral_pack") return "In Spectral pack";
  if (phase === "standard_pack") return "In Standard pack";
  if (phase === "buffoon_pack") return "In Buffoon pack";
  if (phase === "selecting_hand") {
    if (summary.is_boss) return blind ? `In boss blind (${blind})` : "In boss blind";
    if (lower.includes("small")) return "In small blind";
    if (lower.includes("big")) return "In big blind";
    return blind ? `In ${lower}` : "In blind";
  }
  return phaseName(phase);
}

function metaBoxHtml(summary) {
  if (!summary) {
    return `<aside class="meta-box"><div class="meta-empty">No game state</div></aside>`;
  }
  const deck = String(summary.deck_key || "").replace(/^b_/, "").replaceAll("_", " ");
  const deckLabel = deck ? deck.replace(/\b\w/g, (c) => c.toUpperCase()) : "—";
  const control = isControlScreenState({ summary });
  const rows = control
    ? [
        ["Ante", summary.ante],
        ["State", metaStateText(summary)],
        ["Money", `$${summary.dollars}`],
        ["Stake", summary.stake_name || summary.stake || "—"],
        ["Deck", deckLabel],
      ]
    : [
        ["Ante", summary.ante],
        ["Round", summary.round],
        ["State", metaStateText(summary)],
        ["Score", `${Math.round(summary.chips)} / ${Math.round(summary.blind_chips)}`],
        ["Money", `$${summary.dollars}`],
        ["Hands", summary.hands_left],
        ["Discards", summary.discards_left],
        ["Stake", summary.stake_name || summary.stake || "—"],
        ["Deck", deckLabel],
      ];
  const body = rows
    .map(([k, v]) => `<tr><th>${esc(k)}</th><td>${esc(v)}</td></tr>`)
    .join("");
  return `<aside class="meta-box"><div class="meta-title">Run</div><table class="meta-table"><tbody>${body}</tbody></table></aside>`;
}

function isRoundEvalState(st) {
  const summary = st && st.summary;
  return !!(summary && summary.phase === "round_eval");
}

function isControlScreenState(st) {
  const summary = st && st.summary;
  return !!(summary && (summary.phase === "win_screen" || summary.phase === "game_over"));
}

function previewActive() {
  if (S.playMode === "play") {
    // Manual play always previews; Auto lets the user turn preview off.
    return !(S.autoplay && S.autoplay.auto) || !!S.preview;
  }
  return true;
}

function autoInferEnabled() {
  if (S.playMode === "play") {
    return previewActive();
  }
  return !!S.autoAsk;
}

function parseSemver(v) {
  const parts = String(v || "").split(".").map((x) => parseInt(x, 10));
  return [parts[0] || 0, parts[1] || 0, parts[2] || 0];
}

function versionAtLeast(v, min) {
  const a = parseSemver(v);
  const b = parseSemver(min);
  for (let i = 0; i < 3; i++) {
    if (a[i] !== b[i]) return a[i] > b[i];
  }
  return true;
}

function installedModVersion(dash) {
  const h = dash && dash.mod_health;
  return h && h.installed ? h.mod_version || null : null;
}

function installedSupportsActions(dash) {
  const v = installedModVersion(dash);
  return !!v && versionAtLeast(v, "0.5.1");
}

function actionCapabilityNotice(state) {
  if (!state || !state.summary) {
    if (state && state.status === "no_game") return "Balatro folder not found. Set it in Setup.";
    if (state && state.status === "error") {
      return "The state file is unreadable right now. Make sure Balatro is running with the Client Bridge Mod loaded, then try again.";
    }
    if (state && state.status === "missing") {
      return "State file not found. Start Balatro (restart it if it is already open) and get to a decision point.";
    }
    return "Waiting for the game state. Start Balatro (restart it if it is already open) and get to a decision point.";
  }
  if (state.can_act) return "";
  if (!state.mod_version || !state.action_protocol) {
    return "Balatro is still running an older Client Bridge Mod (not Lovely). Fully restart Balatro so Client Bridge Mod 0.5.1 loads, then try Play mode.";
  }
  return "Play mode needs Client Bridge Mod 0.5.1 or newer. Repair it in Setup, then fully restart Balatro.";
}

function renderToasts() {
  const root = document.getElementById("toast-root");
  if (!root) return;
  root.innerHTML = S.toasts
    .map(
      (t) =>
        `<div class="toast ${esc(t.kind || "")}"><span class="toast-msg">${esc(t.text)}</span><button type="button" class="toast-close" data-toast-close="${esc(t.id)}" aria-label="Dismiss">×</button></div>`
    )
    .join("");
}

function dismissToast(id) {
  const entry = S.toasts.find((t) => t.id === id);
  if (!entry) return;
  clearTimeout(entry.timer);
  S.toasts = S.toasts.filter((t) => t.id !== id);
  renderToasts();
}

function showToast(msg, kind) {
  const text = msg === null || msg === undefined ? "" : String(msg).trim();
  if (!text) return;
  const k = kind || "";
  let entry = S.toasts.find((t) => t.text === text && t.kind === k);
  if (entry) {
    clearTimeout(entry.timer);
  } else {
    entry = { id: S.nextToastId++, text, kind: k, timer: null };
    S.toasts.push(entry);
    while (S.toasts.length > 3) {
      const old = S.toasts.shift();
      clearTimeout(old.timer);
    }
  }
  entry.timer = setTimeout(() => dismissToast(entry.id), 30000);
  renderToasts();
}

function notifyOnce(key, msg, kind) {
  if (!msg) {
    delete S.noticesShown[key];
    return;
  }
  const text = String(msg);
  if (S.noticesShown[key] === text) return;
  S.noticesShown[key] = text;
  showToast(text, kind || "bad");
}

function selectedCompatWarning(dash) {
  if (!dash || !dash.models) return null;
  const selectedCard = dash.models.find((m) => m.id === dash.selected_model);
  return selectedCard && selectedCard.installed && selectedCard.unavailable_reason && /Barlo Client|unsupported/i.test(selectedCard.unavailable_reason)
    ? `${selectedCard.unavailable_reason} Your installed revision stays active and usable.`
    : null;
}

function installedModelCount() {
  return ((S.dashboard && S.dashboard.models) || []).reduce(
    (n, m) => n + ((m.installed_revisions || []).length ? 1 : 0),
    0
  );
}

function syncNotices() {
  const dash = S.dashboard;
  const st = S.state;
  const health = dash && dash.mod_health;
  const healthIssues = health && health.issues && health.issues.length ? health.issues.join(" ") : null;
  notifyOnce("health", healthIssues, "bad");
  notifyOnce(
    "registry",
    dash && dash.registry_error
      ? `Couldn't refresh the model list: ${dash.registry_error}${!dash.has_registry ? " Check your internet connection and press Refresh list." : ""}`
      : null,
    "bad"
  );
  notifyOnce("selectedCompat", selectedCompatWarning(dash), "bad");
  notifyOnce(
    "watch",
    dash && dash.watch_error && st && (st.status === "error" || st.status === "missing") ? dash.watch_error : null,
    "bad"
  );
  notifyOnce("version", st && st.version_warning ? `Version warning: ${st.version_warning}` : null, "bad");
  const hs = dash && dash.helper_setup;
  notifyOnce(
    "helperReady",
    hs && hs.phase === "ready" && hs.needs_restart ? "Client Bridge Mod installed. Restart Balatro completely." : null,
    "good"
  );
  notifyOnce(
    "capability",
    st && st.summary && !st.can_act && dash && installedSupportsActions(dash) ? actionCapabilityNotice(st) : null,
    "bad"
  );
  notifyOnce("autoplay", S.autoplay && S.autoplay.last_error ? S.autoplay.last_error : null, "bad");
}

// ---------------------------------------------------------------------------
// Data loading
// ---------------------------------------------------------------------------

async function loadInitial() {
  try {
    const [info, dashboard, state, autoplay, devTrace, hideConsole] = await Promise.all([
      invoke("get_app_info"),
      invoke("get_dashboard"),
      invoke("get_state"),
      invoke("get_autoplay_status"),
      invoke("get_dev_trace"),
      invoke("get_hide_lovely_console"),
    ]);
    S.info = info;
    S.dashboard = dashboard;
    S.state = state;
    S.autoplay = autoplay || S.autoplay;
    S.playMode = (autoplay && autoplay.mode) || "ask";
    S.devTrace = devTrace || S.devTrace;
    S.hideLovelyConsole = typeof hideConsole === "boolean" ? hideConsole : true;
    S.lovelyConsoleNotice = (dashboard && dashboard.lovely_console_notice) || null;
    S.aiRunsCount = !!(info && info.ai_runs_count);
    updateJokerSeenMemory(state);
    installEventListeners();
    renderIfChanged();
  } catch (e) {
    showToast("Could not load app state: " + e, "bad");
  }
}

async function loadDashboard() {
  try {
    const before = JSON.stringify(S.dashboard);
    const dashboard = await invoke("get_dashboard");
    if (JSON.stringify(dashboard) !== before) {
      S.dashboard = dashboard;
      S.lovelyConsoleNotice = (dashboard && dashboard.lovely_console_notice) || null;
      renderIfChanged();
    }
  } catch (e) {
    // Avoid spamming toasts on transient errors; surface in the UI instead.
    S.dashboard = S.dashboard || null;
  }
}

async function loadState() {
  try {
    const state = await invoke("get_state");
    const prevDecision = S.state ? decisionKey(S.state) : null;
    const newDecision = decisionKey(state);
    S.state = state;
    updateJokerSeenMemory(state);
    if (newDecision !== prevDecision) {
      S.recommendation = null;
      S.recKey = null;
      S.recHandKey = null;
      S.recJokerKey = null;
      S.recFlash = false;
      S.lastAutoKey = null;
    }
    let startedAuto = false;
    if (
      autoInferEnabled() &&
      !S.busy.ask &&
      newDecision &&
      newDecision !== S.lastAutoKey &&
      state &&
      state.status === "ready" &&
      !state.stale &&
      state.summary &&
      !isRoundEvalState(state) &&
      !isControlScreenState(state)
    ) {
      S.lastAutoKey = newDecision;
      S.deferRenderForAsk = true;
      startedAuto = true;
      actions.ask();
    }
    if (!startedAuto && !(S.busy.ask && S.deferRenderForAsk)) renderIfChanged();
  } catch (e) {
    // Ignore polling errors; next poll retries.
  }
}

async function loadAutoplayStatus() {
  try {
    const editing = S.autoDelayEditing;
    const localDelay = S.autoplay ? S.autoplay.auto_delay_ms : null;
    const before = JSON.stringify([S.playMode, S.autoplay]);
    const st = await invoke("get_autoplay_status");
    if (st && editing && localDelay !== null && localDelay !== undefined) {
      st.auto_delay_ms = localDelay;
    }
    S.autoplay = st || S.autoplay;
    S.playMode = (st && st.mode) || "ask";
    if (S.playMode !== "play" || !(S.autoplay && S.autoplay.auto)) S.autoSettingsOpen = false;
    if (!editing && JSON.stringify([S.playMode, S.autoplay]) !== before) renderIfChanged();
  } catch (_) {
    // Ignore transient polling errors.
  }
}

function maybeAutoInfer() {
  const state = S.state;
  const key = decisionKey(state);
  if (
    !autoInferEnabled() ||
    S.busy.ask ||
    !key ||
    !state ||
    state.status !== "ready" ||
    state.stale ||
    !state.summary ||
    isRoundEvalState(state) ||
    isControlScreenState(state) ||
    (S.recommendation && S.recKey === key)
  ) {
    return;
  }
  S.lastAutoKey = key;
  S.deferRenderForAsk = true;
  actions.ask();
}

function installEventListeners() {
  if (tauri && tauri.event && tauri.event.listen) {
    tauri.event.listen("download-progress", (event) => {
      const p = event.payload;
      S.downloads[p.model_id] = { downloaded: p.downloaded, total: p.total };
      renderIfChanged();
    });
    tauri.event.listen("app-update-progress", (event) => {
      const p = event.payload;
      S.appUpdateProgress = { downloaded: p.downloaded, total: p.total };
      renderIfChanged();
    });
  }
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

async function withBusy(key, fn) {
  if (S.busy[key]) return;
  S.busy[key] = true;
  renderIfChanged();
  try {
    await fn();
  } catch (e) {
    showToast(String(e && e.message ? e.message : e), "bad");
  } finally {
    S.busy[key] = false;
    renderIfChanged();
  }
}

const actions = {
  tab(el) {
    S.tab = el.dataset.tab;
    S.modelMenuOpen = false;
    renderIfChanged(true);
  },
  toggleModelMenu() {
    S.modelMenuOpen = !S.modelMenuOpen;
    renderIfChanged(true);
  },
  async selectModelOption(el) {
    const modelId = el.dataset.model;
    const revision = el.dataset.revision;
    S.modelMenuOpen = false;
    await withBusy("select", async () => {
      await invoke("select_model", { modelId, revision });
      S.dashboard = await invoke("get_dashboard");
      showToast("Model selected.", "good");
    });
  },
  async browseFolder() {
    try {
      const selected = await invoke("plugin:dialog|open", {
        options: { directory: true, multiple: false, title: "Select your Balatro folder" },
      });
      const path = Array.isArray(selected) ? selected[0] : selected;
      if (path) {
        await actions.setGamePathValue(path);
      }
    } catch (e) {
      showToast("Couldn't open the folder picker. Paste the path into the box instead.", "bad");
    }
  },
  async setGamePath() {
    const input = document.getElementById("manual-path");
    const path = input ? input.value.trim() : S.manualPath.trim();
    if (!path) {
      showToast("Enter the folder that contains Balatro.exe or Balatro.app.", "bad");
      return;
    }
    await actions.setGamePathValue(path);
  },
  async setGamePathValue(path) {
    await withBusy("paths", async () => {
      await invoke("set_game_dir", { path });
      S.dashboard = await invoke("get_dashboard");
      S.state = await invoke("get_state");
      S.installReport = null;
      showToast("Balatro folder saved.", "good");
    });
  },
  async autoDetect() {
    await withBusy("paths", async () => {
      await invoke("set_game_dir", { path: null });
      S.dashboard = await invoke("get_dashboard");
      S.state = await invoke("get_state");
      showToast("Looked for Balatro automatically.", "good");
    });
  },
  async installMod() {
    await withBusy("install", async () => {
      try {
        // null lets the backend use its bundled MOD_VERSION; never hardcode the
        // mod version in the UI (it would go stale on a mod upgrade).
        S.installReport = await invoke("install_companion_mod", { version: null });
        S.dashboard = await invoke("get_dashboard");
        try {
          S.autoplay = await invoke("get_autoplay_status");
          S.playMode = S.autoplay.mode || "ask";
        } catch (_) {
          // ignore status refresh errors
        }
        showToast(`Client Bridge Mod v${S.installReport.mod_version} installed. Restart Balatro completely.`, "good");
        const installWarnings = (S.installReport.warnings || []).filter(
          (w) => !/Steam is running/i.test(w)
        );
        for (const warning of installWarnings) showToast(warning, "bad");
      } catch (e) {
        try {
          S.dashboard = await invoke("get_dashboard");
        } catch (_) {
          // keep the previous dashboard if refresh fails
        }
        showToast("Setup failed: " + String(e && e.message ? e.message : e), "bad");
      }
    });
  },
  async uninstallMod() {
    if (!window.confirm("Remove the Client Bridge Mod and restore any backed-up files?")) return;
    await withBusy("uninstall", async () => {
      await invoke("uninstall_companion_mod");
      S.installReport = null;
      S.dashboard = await invoke("get_dashboard");
      try {
        S.autoplay = await invoke("get_autoplay_status");
        S.playMode = S.autoplay.mode || "ask";
      } catch (_) {
        S.playMode = "ask";
      }
      showToast("Client Bridge Mod removed and backups restored.", "good");
    });
  },
  async launchGameLovely() {
    try {
      await invoke("launch_game_lovely");
      showToast("Launching Balatro through Lovely…", "good");
    } catch (e) {
      showToast("Launch failed: " + String(e && e.message ? e.message : e), "bad");
    }
  },
  async importLocalModel() {
    try {
      const selected = await invoke("plugin:dialog|open", {
        options: {
          directory: true,
          multiple: false,
          title: "Select a folder with model.json and model.safetensors",
        },
      });
      const path = Array.isArray(selected) ? selected[0] : selected;
      if (!path) return;
      await withBusy("import", async () => {
        const installed = await invoke("import_local_model", { path });
        S.dashboard = await invoke("get_dashboard");
        showToast(`Imported ${installed.model_id} (${shortRev(installed.revision)}).`, "good");
      });
    } catch (e) {
      showToast("Import failed: " + String(e && e.message ? e.message : e), "bad");
    }
  },
  async refreshRegistry() {
    await withBusy("registry", async () => {
      await invoke("refresh_registry");
      S.dashboard = await invoke("get_dashboard");
      showToast("Model list refreshed.", "good");
    });
  },
  async downloadModel(el) {
    const modelId = el.dataset.model;
    S.busy["dl:" + modelId] = true;
    S.downloads[modelId] = { downloaded: 0, total: 0 };
    renderIfChanged();
    try {
      const res = await invoke("download_model_cmd", { modelId });
      const rev = res && res.installed ? shortRev(res.installed.revision) : shortRev(modelId);
      const sha = res && res.installed && res.installed.sha256 ? ` · sha256 ${String(res.installed.sha256).slice(0, 12)}…` : "";
      let msg = `Model downloaded and verified (rev ${rev}${sha}).`;
      if (res && res.activated && res.previous_revision) {
        msg = `Updated to rev ${rev}${sha} and now active.`;
      } else if (res && res.activated) {
        msg = `Installed rev ${rev}${sha} and selected it.`;
      }
      if (res && res.prune_failures && res.prune_failures.length) {
        msg += ` Old revision cleanup failed (${res.prune_failures.join("; ")}) — delete it from the Models list.`;
        showToast(msg, "bad");
      } else {
        showToast(msg, "good");
      }
      delete S.downloads[modelId];
    } catch (e) {
      const msg = String(e && e.message ? e.message : e);
      showToast(msg.toLowerCase().includes("cancel") ? "Download cancelled." : "Download failed: " + msg, "bad");
      delete S.downloads[modelId];
    } finally {
      S.busy["dl:" + modelId] = false;
      S.dashboard = await invoke("get_dashboard");
      renderIfChanged(true);
    }
  },
  async cancelDownload(el) {
    const modelId = el.dataset.model;
    try {
      await invoke("cancel_model_download", { modelId });
      showToast("Cancelling download…");
    } catch (e) {
      showToast(String(e), "bad");
    }
  },
  async selectModel(el) {
    const modelId = el.dataset.model;
    const revision = el.dataset.revision;
    await withBusy("select", async () => {
      await invoke("select_model", { modelId, revision });
      S.dashboard = await invoke("get_dashboard");
      showToast("Model selected.", "good");
    });
  },
  async deleteModel(el) {
    const modelId = el.dataset.model;
    const revisions = String(el.dataset.revisions || el.dataset.revision || "")
      .split(",")
      .filter(Boolean);
    if (!revisions.length) return;
    const name = el.dataset.name || modelId;
    const extra = revisions.length > 1 ? ` (${revisions.length} installed revisions)` : "";
    if (!window.confirm(`Delete ${name}${extra} from this computer?`)) return;
    await withBusy("delete:" + modelId, async () => {
      for (const revision of revisions) {
        await invoke("delete_model", { modelId, revision });
      }
      S.dashboard = await invoke("get_dashboard");
      showToast("Model deleted.", "good");
    });
  },
  async downloadUpdate(el) {
    const modelId = el.dataset.model;
    await actions.downloadModel(el);
  },
  async dismissUpdate(el) {
    const modelId = el.dataset.model;
    await withBusy("dismiss:" + modelId, async () => {
      await invoke("dismiss_update", { modelId });
      S.dashboard = await invoke("get_dashboard");
    });
  },
  async ask() {
    if (S.busy.ask) return;
    if (isRoundEvalState(S.state) || isControlScreenState(S.state)) return;
    // Auto-advice in Ask mode should quietly wait for a model instead of
    // popping an error every time the button/state is refreshed.
    if (S.playMode !== "play" && S.autoAsk && installedModelCount() === 0) return;
    const askedDecision = decisionKey(S.state);
    const askedHand = handOrderKey(S.state);
    const askedJoker = jokerOrderKey(S.state);
    S.busy.ask = true;
    if (!S.deferRenderForAsk) renderIfChanged();
    try {
      const res = await invoke("ask_barlo");
      if (decisionKey(S.state) !== askedDecision) {
        // State changed while inference was running; drop the stale result
        // and retry for the new state if auto-advise is on.
        S.recommendation = null;
        S.recKey = null;
        S.recHandKey = null;
        S.recJokerKey = null;
        if (S.autoAsk) S.autoAskRetry = true;
      } else if (res.ok && res.recommendation) {
        S.recommendation = res.recommendation;
        S.recKey = askedDecision;
        S.recHandKey = askedHand;
        S.recJokerKey = askedJoker;
        S.recFlash = true;
      } else {
        // Keep the previous recommendation/centre view unchanged; only show
        // the error in the corner toast stack.
        showToast(res.error || "Inference failed.", "bad");
      }
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
    } finally {
      S.busy.ask = false;
      S.deferRenderForAsk = false;
      const retry = S.autoAskRetry;
      S.autoAskRetry = false;
      const force = S.recFlash;
      renderIfChanged(force);
      if (
        retry &&
        autoInferEnabled() &&
        S.state &&
        S.state.status === "ready" &&
        !S.state.stale &&
        S.state.summary &&
        !isRoundEvalState(S.state) &&
        !isControlScreenState(S.state)
      ) {
        S.lastAutoKey = decisionKey(S.state);
        actions.ask();
      }
    }
  },
  async setPlayMode(el) {
    const mode = el.dataset.mode;
    await withBusy("mode", async () => {
      try {
        const st = await invoke("set_play_mode", { mode });
        S.autoplay = st;
        S.playMode = st.mode || mode;
        if (S.playMode !== "play") S.autoSettingsOpen = false;
        if (S.playMode === "play") {
          const key = decisionKey(S.state);
          if (!S.recommendation || S.recKey !== key) {
            S.recommendation = null;
            S.recKey = null;
            S.recHandKey = null;
            S.recJokerKey = null;
            S.recFlash = false;
          }
        }
        renderIfChanged(true);
        maybeAutoInfer();
      } catch (e) {
        showToast(String(e && e.message ? e.message : e), "bad");
      }
    });
  },
  async startAutoplay() {
    if (S.playMode !== "play" || !(S.autoplay && S.autoplay.auto)) return;
    try {
      const st = await invoke("start_autoplay");
      S.autoplay = st || S.autoplay;
      S.playMode = (st && st.mode) || "play";
      renderIfChanged(true);
      maybeAutoInfer();
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
      try {
        S.autoplay = await invoke("get_autoplay_status");
        S.playMode = S.autoplay.mode || S.playMode;
      } catch (_) {
        // ignore status refresh errors
      }
      renderIfChanged(true);
    }
  },
  async playMove() {
    if (S.playMode !== "play" || (S.autoplay && S.autoplay.auto) || S.busy.play) return;
    await withBusy("play", async () => {
      try {
        const st = await invoke("play_move");
        S.autoplay = st;
        S.playMode = st.mode || "play";
      } catch (e) {
        const msg = String(e && e.message ? e.message : e);
        showToast(msg, "bad");
        try {
          S.autoplay = await invoke("get_autoplay_status");
          S.playMode = S.autoplay.mode || S.playMode;
        } catch (_) {
          // ignore status refresh errors
        }
      }
    });
  },
  async stopAutoplay() {
    try {
      const st = await invoke("stop_autoplay");
      S.autoplay = st;
      S.playMode = st.mode || "ask";
      S.busy.play = false;
      renderIfChanged(true);
      showToast("Stopped auto-play.", "good");
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
    }
  },
  toggleAutoSettings() {
    S.autoSettingsOpen = !S.autoSettingsOpen;
    renderIfChanged(true);
  },
  togglePreview(checked) {
    S.preview = !!checked;
    try {
      localStorage.setItem("barlo-preview", S.preview ? "1" : "0");
    } catch (_) {
      // ignore storage failures
    }
    renderIfChanged(true);
    if (S.preview) maybeAutoInfer();
  },
  async toggleAutoRunOption(kind, checked) {
    const st = S.autoplay || {};
    const startNewRuns = kind === "startNewRuns" ? !!checked : !!st.start_new_runs;
    const goesIntoEndless = kind === "goesIntoEndless" ? !!checked : !!st.goes_into_endless;
    try {
      const res = await invoke("set_auto_run_options", {
        startNewRuns,
        goesIntoEndless,
      });
      S.autoplay = res || S.autoplay;
      S.playMode = (res && res.mode) || S.playMode;
      renderIfChanged(true);
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },
  async toggleAiRunsCount(checked) {
    try {
      await invoke("set_ai_runs_count", { enabled: !!checked });
      S.aiRunsCount = !!checked;
      renderIfChanged(true);
      showToast(
        checked
          ? "AI-supported runs will count for unlocks and achievements."
          : "AI-supported runs will not count for unlocks and achievements.",
        "good"
      );
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },
  async toggleAutoAsk(checked) {
    if (S.playMode === "play") {
      if (!checked) S.autoSettingsOpen = false;
      try {
        const st = await invoke("set_auto_play", { auto: !!checked });
        S.autoplay = st;
        S.playMode = st.mode || "play";
        if (!st || !st.auto) S.autoSettingsOpen = false;
        renderIfChanged(true);
        maybeAutoInfer();
      } catch (e) {
        showToast(String(e && e.message ? e.message : e), "bad");
        renderIfChanged(true);
      }
      return;
    }
    S.autoAsk = !!checked;
    try {
      localStorage.setItem("barlo-auto-ask", S.autoAsk ? "1" : "0");
    } catch (_) {
      // ignore storage failures
    }
    const key = decisionKey(S.state);
    if (
      S.autoAsk &&
      !S.busy.ask &&
      S.state &&
      S.state.status === "ready" &&
      !S.state.stale &&
      S.state.summary &&
      !isRoundEvalState(S.state) &&
      !isControlScreenState(S.state) &&
      !(S.recommendation && S.recKey === key)
    ) {
      S.lastAutoKey = key;
      actions.ask();
    }
    renderIfChanged(true);
  },
  toggleHistory() {
    S.historyOpen = !S.historyOpen;
    renderIfChanged(true);
  },
  previewAutoDelay(value) {
    const delayMs = Math.max(0, Math.min(10000, Math.round(Number(value) || 0)));
    S.autoDelayEditing = true;
    if (S.autoplay) S.autoplay.auto_delay_ms = delayMs;
    const label = document.querySelector(".auto-delay-value");
    if (label) label.textContent = (delayMs / 1000).toFixed(1) + "s";
  },
  async setAutoDelay(value) {
    const delayMs = Math.max(0, Math.min(10000, Math.round(Number(value) || 0)));
    const requested = delayMs;
    if (S.autoplay) S.autoplay.auto_delay_ms = delayMs;
    try {
      const st = await invoke("set_auto_delay", { delayMs });
      // A newer drag may have started while this request was in flight.
      if (S.autoDelayEditing && S.autoplay && S.autoplay.auto_delay_ms !== requested) {
        return;
      }
      S.autoDelayEditing = false;
      S.autoplay = st || S.autoplay;
      S.playMode = (st && st.mode) || S.playMode;
      renderIfChanged(true);
    } catch (e) {
      if (S.autoDelayEditing && S.autoplay && S.autoplay.auto_delay_ms !== requested) {
        return;
      }
      S.autoDelayEditing = false;
      showToast(String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },

  async toggleHideLovelyConsole(checked) {
    try {
      const warnings = await invoke("set_hide_lovely_console", { hidden: !!checked });
      S.hideLovelyConsole = !!checked;
      S.lovelyConsoleNotice = warnings && warnings.length ? warnings.join(" ") : null;
      renderIfChanged(true);
      if (!(warnings && warnings.length)) {
        if (!(S.dashboard && S.dashboard.mod_health && S.dashboard.mod_health.installed)) {
          showToast("Saved. The setting will apply when the Client Bridge Mod is installed.", "good");
        } else {
          showToast(
            checked
              ? "Lovely console will be hidden on next Balatro launch."
              : "Lovely console will show on next Balatro launch.",
            "good"
          );
        }
      }
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },
  async toggleDevTrace(checked) {
    try {
      const st = await invoke("set_dev_trace", { enabled: !!checked });
      S.devTrace = st || S.devTrace;
      renderIfChanged(true);
    } catch (e) {
      showToast(String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },
  toggleSidebar() {
    S.sidebarCollapsed = !S.sidebarCollapsed;
    try {
      localStorage.setItem("barlo-sidebar-collapsed", S.sidebarCollapsed ? "1" : "0");
    } catch (_) {
      // ignore storage failures
    }
    renderIfChanged(true);
  },
  goModels() {
    S.tab = "models";
    renderIfChanged(true);
  },
  async saveModConfig() {
    const enabled = document.getElementById("cfg-enabled").checked;
    const pollMs = Number(document.getElementById("cfg-poll").value) || 200;
    await withBusy("cfg", async () => {
      await invoke("set_mod_config", { enabled, pollMs: Math.round(pollMs) });
      S.modConfig = { enabled, poll_ms: Math.round(pollMs) };
      showToast("Mod settings saved.", "good");
    });
  },
  async loadLogs() {
    await withBusy("logs", async () => {
      S.logs = await invoke("get_logs");
    });
  },
  async openCard(el) {
    const url = el.dataset.url;
    if (!url) return;
    try {
      await invoke("open_url", { url });
    } catch (e) {
      showToast("Could not open model card: " + String(e && e.message ? e.message : e), "bad");
    }
  },
  togglePerDeck() {
    S.showPerDeck = !S.showPerDeck;
    renderIfChanged(true);
  },
  toggleModelInfo(el) {
    const id = el.dataset.model;
    S.modelInfo = S.modelInfo === id ? null : id;
    renderIfChanged(true);
  },
  async checkAppUpdate() {
    await withBusy("updateCheck", async () => {
      try {
        const st = await invoke("check_app_update", { manual: true });
        S.dashboard = await invoke("get_dashboard");
        if (st && st.installed_version) {
          showToast("Update installed. Restart Barlo to use it.", "good");
        } else if (st && st.checking) {
          showToast("Checking for updates…");
        } else if (st && st.error) {
          showToast("Update check failed: " + st.error, "bad");
        } else if (st && st.available) {
          showToast(`Barlo Client v${st.available.version} is available.`, "good");
        } else {
          showToast("Barlo Client is up to date.", "good");
        }
      } catch (e) {
        showToast("Update check failed: " + String(e && e.message ? e.message : e), "bad");
      }
    });
  },
  async installAppUpdate() {
    if (S.busy.updateInstall) return;
    S.busy.updateInstall = true;
    S.appUpdateProgress = { downloaded: 0, total: null };
    renderIfChanged(true);
    try {
      const st = await invoke("install_app_update");
      S.appUpdateProgress = null;
      S.dashboard = await invoke("get_dashboard");
      if (st && st.installed_version) {
        showToast(`Update v${st.installed_version} installed. Restart Barlo to use it.`, "good");
      }
    } catch (e) {
      S.appUpdateProgress = null;
      showToast("Update failed: " + String(e && e.message ? e.message : e), "bad");
      try {
        S.dashboard = await invoke("get_dashboard");
      } catch (_) {
        // keep previous status
      }
    } finally {
      S.busy.updateInstall = false;
      S.appUpdateProgress = null;
      renderIfChanged(true);
    }
  },
  async dismissAppUpdate() {
    try {
      await invoke("dismiss_app_update");
      S.dashboard = await invoke("get_dashboard");
      renderIfChanged(true);
    } catch (e) {
      showToast("Could not dismiss update: " + String(e && e.message ? e.message : e), "bad");
    }
  },
  async toggleAutoCheckUpdates(checked) {
    try {
      await invoke("set_auto_check_updates", { enabled: !!checked });
      S.dashboard = await invoke("get_dashboard");
      showToast(
        checked ? "Barlo Client will check for updates on startup." : "Startup update checks are off.",
        "good"
      );
      renderIfChanged(true);
    } catch (e) {
      showToast("Could not save update setting: " + String(e && e.message ? e.message : e), "bad");
      renderIfChanged(true);
    }
  },
  async restartApp() {
    try {
      await invoke("restart_app");
    } catch (e) {
      showToast("Could not restart Barlo: " + String(e && e.message ? e.message : e), "bad");
    }
  },
  async cleanupAll() {
    const dash = S.dashboard || {};
    const paths = dash.paths;
    const dataDir = (S.info && S.info.data_dir) || "the Barlo app data folder";
    const lines = [
      `- ${dataDir} (downloaded models, settings, logs, registry cache, mod manifest, Lovely cache)`,
      paths
        ? `- Client Bridge Mod and Lovely files in ${paths.game_dir} (backups restored; saves and unrelated mods are untouched)`
        : "- Client Bridge Mod and Lovely files (backups restored; saves and unrelated mods are untouched)",
    ];
    const ok = window.confirm(
      "Remove all Barlo data and the Client Bridge Mod?\n\nThis will remove:\n" +
        lines.join("\n") +
        "\n\nBarlo will close after cleanup. You can then uninstall the Barlo Client app normally."
    );
    if (!ok) return;
    await withBusy("cleanup", async () => {
      try {
        const report = await invoke("cleanup_all");
        const modCount = report && report.mod_paths ? report.mod_paths.length : 0;
        window.alert(
          `Barlo data removed.\n\nRemoved ${modCount} Client Bridge Mod/Lovely path(s) and the app data folder. You can now uninstall Barlo Client.`
        );
        try {
          await invoke("quit_app");
        } catch (_) {
          window.close();
        }
      } catch (e) {
        showToast("Cleanup failed: " + String(e && e.message ? e.message : e), "bad");
        try {
          S.dashboard = await invoke("get_dashboard");
        } catch (_) {
          // keep previous dashboard
        }
      }
    });
  },
  async quit() {
    try {
      await invoke("quit_app");
    } catch (_) {
      window.close();
    }
  },
};

window.barlo = actions;

function bindInputs() {
  const pathInput = document.getElementById("manual-path");
  if (pathInput) {
    pathInput.addEventListener("input", (e) => {
      S.manualPath = e.target.value;
    });
  }
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

function isRedSuit(suit) {
  return suit === "♥" || suit === "♦";
}

function cardSubTags(card) {
  const tags = [];
  if (card.edition) tags.push(card.edition);
  if (card.seal) tags.push(card.seal + " seal");
  if (card.enhancement) tags.push(card.enhancement);
  if (card.debuff) tags.push("debuffed");
  if (card.eternal) tags.push("eternal");
  if (card.rental) tags.push("rental");
  if (card.perishable > 0) tags.push("perishable " + Math.max(0, card.perishable - 1));
  if (card.detail) tags.push(card.detail);
  return tags;
}

function jokerStatusTags(card) {
  const tags = [];
  if (card.face_down) tags.push("face down");
  if (card.eternal) tags.push("eternal");
  if (card.rental) tags.push("rental");
  if (card.perishable > 0) tags.push("perishable " + Math.max(0, card.perishable - 1));
  return tags;
}

function playingCardHtml(card, index, opts) {
  opts = opts || {};
  const classes = ["playing-card"];
  if (card.kind === "hidden") classes.push("hidden");
  if (card.kind === "playing" && isRedSuit(card.suit)) classes.push("red");
  if (opts.selected) classes.push("selected");
  if (opts.tone) classes.push("tone-" + opts.tone);
  if (opts.forced) classes.push("forced");
  if (card.debuff) classes.push("dim");
  const tags = cardSubTags(card);
  const sub = tags.length ? `<span class="sub-tag">${esc(tags[0])}</span>` : "";
  const label = card.kind === "hidden" ? "?" : card.label || card.center || "?";
  return `<div class="${classes.join(" ")}" title="${esc(card.center)}${tags.length ? " · " + esc(tags.join(", ")) : ""}">${esc(label)}${sub}</div>`;
}

function entityLabelHtml(card, group) {
  const label = card.label || card.center || "card";
  if (group === "boosters") {
    return label.split(/\s+/).map(esc).join("<br>");
  }
  return esc(label);
}

function entityCardHtml(card, index, opts) {
  opts = opts || {};
  const classes = ["entity-card"];
  if (opts.group) classes.push("group-" + opts.group);
  if (opts.selected) classes.push("selected");
  if (opts.tone) classes.push("tone-" + opts.tone);
  const isJoker = opts.group === "jokers" || String(card.center || "").startsWith("j_");
  const meta = [];
  if (isJoker) {
    meta.push(...jokerStatusTags(card));
  } else {
    if (card.edition) meta.push(card.edition);
    if (card.seal) meta.push(card.seal + " seal");
    if (card.enhancement) meta.push(card.enhancement);
    if (card.debuff) meta.push("debuffed");
    if (card.eternal) meta.push("eternal");
    if (card.rental) meta.push("rental");
    if (card.perishable > 0) meta.push("perishable " + Math.max(0, card.perishable - 1));
  }
  const detail = !isJoker && card.detail ? `<span class="entity-detail">${esc(card.detail)}</span>` : "";
  const metaText = meta.join(" · ");
  const showCost = opts.showCost && card.cost !== undefined && card.cost !== null;
  const cost = showCost ? `<span class="cost-badge">$${esc(card.cost)}</span>` : "";
  const badge = opts.orderPos ? `<span class="order-badge">${esc(opts.orderPos)}</span>` : "";
  const tip = [card.center, ...meta].filter(Boolean).join(" · ");
  return `<div class="${classes.join(" ")}" title="${esc(tip)}">${badge}<div class="entity-title">${entityLabelHtml(card, opts.group)}</div>${detail}${metaText ? `<span class="sub-tag">${esc(metaText)}</span>` : ""}${cost}</div>`;
}

// Moves cards without playing them: the jokers, or the cards held in hand.
function isReorder(action) {
  return !!action && (action.action === "REORDER_JOKERS" || action.action === "REORDER_HAND");
}

function actionPickArea(action) {
  if (!action) return "none";
  if (action.pick_area) return action.pick_area;
  if (action.action === "REORDER_JOKERS") return "jokers";
  return action.picks && action.picks.length ? "hand" : "none";
}

function actionHighlightIndices(action) {
  if (!action) return [];
  if (isReorder(action)) return (action.picks || []).filter((p) => p >= 0);
  if (action.order && action.order.length) return action.order.map((s) => s.from - 1).filter((i) => i >= 0);
  return (action.picks || []).filter((p) => p >= 0);
}

function actionOrderHtml(action) {
  if (!action || !action.order || !action.order.length) return "";
  const slots = action.order
    .map((slot, i) => {
      const moved = slot.from !== i + 1;
      return `<span class="order-slot ${(moved || !isReorder(action)) ? "moved" : ""}"><span class="slot-label">${esc(slot.label)}</span></span>`;
    })
    .join("");
  return `<div class="order-row">${slots}</div>`;
}

function reorderSatisfied(action, summary) {
  if (!action || action.action !== "REORDER_JOKERS" || !summary) return false;
  const jokers = summary.jokers || [];
  const target = (action.order || []).map((s) => s.label);
  if (!target.length) return false;
  if (jokers.length !== target.length) return false;
  return jokers.every((c, i) => c.label === target[i]);
}

// The hand card each place of a REORDER_HAND target takes, as order keys. The
// positions count in the hand the recommendation was made for.
function handTargetKeys(rec) {
  const hand = (rec.state && rec.state.hand) || [];
  return (rec.action.order || []).map((slot) => cardOrderKey(hand[slot.from - 1]));
}

function handReorderDone(rec, summary) {
  const target = handTargetKeys(rec);
  const hand = (summary && summary.hand) || [];
  return target.length > 0 && target.length === hand.length && hand.every((c, i) => cardOrderKey(c) === target[i]);
}

function reorderDone(rec, summary) {
  if (rec.action.action === "REORDER_HAND") return handReorderDone(rec, summary);
  const target = (rec.action.order || []).map((slot) => slot.label).join(">");
  const seen = S.jokerSeenOrders instanceof Set && S.jokerSeenOrders.has(target);
  return reorderSatisfied(rec.action, summary) || seen;
}

function visibleRecommendation(rec, summary) {
  if (!rec) return null;
  if (isReorder(rec.action)) {
    if (reorderDone(rec, summary)) {
      const alt = rec.alternate_action;
      if (!alt || !alt.action) return null;
      return {
        action: alt.action,
        confidence: alt.confidence,
        value: alt.value,
        state: rec.state,
        model_id: rec.model_id,
        model_display_name: rec.model_display_name,
        inference_ms: rec.inference_ms,
        illegal: rec.illegal,
        alternate_action: null,
      };
    }
  }
  return rec;
}

function actionTargetIndex(action, prefixes) {
  if (!action) return -1;
  for (const prefix of prefixes) {
    if (action.action.startsWith(prefix)) {
      const rest = action.action.slice(prefix.length);
      if (/^\d+$/.test(rest)) return Number(rest);
    }
  }
  return -1;
}

function selectedEntityIndex(action, group) {
  if (!action) return -1;
  if (group === "jokers") return actionTargetIndex(action, ["SELL_JOKER_"]);
  if (group === "consumables") return actionTargetIndex(action, ["USE_CONS_", "SELL_CONS_"]);
  if (group === "shop") return actionTargetIndex(action, ["BUY_USE_", "BUY_"]);
  if (group === "boosters") return actionTargetIndex(action, ["OPEN_"]);
  if (group === "vouchers") return actionTargetIndex(action, ["REDEEM_"]);
  if (group === "pack") return actionTargetIndex(action, ["PICK_"]);
  return -1;
}

function actionToneForRec(rec, action, role) {
  if (action && action.action === "DISCARD") return "discard";
  if (isReorder(action)) return "yellow";
  return "blue";
}

function recActionEntries(rec) {
  const list = [];
  if (rec && rec.action) {
    list.push({ action: rec.action, role: "primary", tone: actionToneForRec(rec, rec.action, "primary") });
  }
  if (rec && rec.alternate_action && rec.alternate_action.action) {
    const a = rec.alternate_action.action;
    list.push({ action: a, role: "alt", tone: actionToneForRec(rec, a, "alt") });
  }
  return list;
}

function isHandPlayAction(action) {
  return !!action && (action.action === "DISCARD" || action.action === "PLAY" || action.action.startsWith("PLAY_"));
}

function actionEntryForArea(rec, area) {
  return recActionEntries(rec).find((e) => actionPickArea(e.action) === area) || null;
}

function reorderEntry(rec) {
  return recActionEntries(rec).find((e) => e.action.action === "REORDER_JOKERS") || null;
}

function selectedEntityFor(rec, group) {
  for (const e of recActionEntries(rec)) {
    const idx = selectedEntityIndex(e.action, group);
    if (idx >= 0) return { index: idx, tone: e.tone };
  }
  return { index: -1, tone: null };
}

function actionToneFor(rec, names) {
  const e = recActionEntries(rec).find((entry) => names.includes(entry.action.action));
  return e ? e.tone : null;
}

function jokersRowHtml(summary, rec) {
  const jokers = summary.jokers || [];
  if (!jokers.length) return "";
  const reorder = reorderEntry(rec);
  const reorderAction = reorder && reorder.action;
  const needsMove = new Set();
  if (reorderAction && reorderAction.order && reorderAction.order.length) {
    const targets = reorderAction.order.map((slot) => slot.label);
    const used = new Set();
    jokers.forEach((card, idx) => {
      const targetPos = targets.findIndex((label, ti) => !used.has(ti) && label === card.label);
      if (targetPos >= 0) {
        used.add(targetPos);
        if (targetPos !== idx) needsMove.add(idx);
      }
    });
  }
  const sell = selectedEntityFor(rec, "jokers");
  const html = jokers
    .map((card, i) =>
      entityCardHtml(card, i, {
        group: "jokers",
        selected: reorderAction ? needsMove.has(i) : sell.index === i,
        tone: reorderAction ? reorder.tone : sell.tone,
        orderPos: null,
      })
    )
    .join("");
  return `<div class="table-row jokers-row"><div class="cards">${html}</div></div>`;
}

function entityRowHtml(title, group, list, rec, opts) {
  opts = opts || {};
  if (!list || !list.length) {
    if (opts.emptyText) {
      return `<div class="table-row ${esc(group)}-row empty-row"><div class="empty">${esc(opts.emptyText)}</div></div>`;
    }
    return "";
  }
  const sel = selectedEntityFor(rec, group);
  const cards = list
    .map((card, i) =>
      entityCardHtml(card, i, {
        group,
        selected: sel.index === i,
        tone: sel.tone,
        showCost: group === "shop" || group === "boosters" || group === "vouchers",
      })
    )
    .join("");
  return `<div class="table-row ${esc(group)}-row"><div class="cards">${cards}</div></div>`;
}

function handRowHtml(summary, rec) {
  const hand = summary.hand || [];
  if (!hand.length) return "";
  const forced = new Set(summary.forced || []);
  const handEntry = actionEntryForArea(rec, "hand");
  const handAction = handEntry && handEntry.action;
  const tone = handEntry && handEntry.tone;
  const selected = new Set();
  if (handAction && handAction.action === "REORDER_HAND") {
    // Mark the cards that are not where the target order has them.
    const target = handTargetKeys(rec);
    hand.forEach((card, i) => {
      if (cardOrderKey(card) !== target[i]) selected.add(i);
    });
  } else if (handAction) {
    if (handAction.order && handAction.order.length) {
      const used = new Set();
      for (const slot of handAction.order) {
        let idx = slot.from - 1;
        if (!(idx >= 0 && idx < hand.length && hand[idx].label === slot.label && !used.has(idx))) {
          idx = hand.findIndex((card, i) => !used.has(i) && card.label === slot.label);
        }
        if (idx >= 0 && idx < hand.length && !used.has(idx)) {
          used.add(idx);
          selected.add(idx);
        }
      }
    } else {
      for (const idx of actionHighlightIndices(handAction)) {
        if (idx >= 0 && idx < hand.length) selected.add(idx);
      }
    }
  }
  const cards = hand
    .map((card, i) =>
      playingCardHtml(card, i, {
        selected: selected.has(i),
        tone: selected.has(i) ? tone : null,
        forced: forced.has(i),
      })
    )
    .join("");
  return `<div class="table-row hand-row"><div class="hand-cards">${cards}</div></div>`;
}

function tableHintsHtml(summary) {
  const hints = [];
  if (summary.forced && summary.forced.length) {
    hints.push(`<span class="table-hint gold">Highlighted cards are forced by the boss blind</span>`);
  }
  // if (summary.consumables && summary.consumables.some((c) => c.center === "c_fool")) {
  //   hints.push(`<span class="table-hint">The Fool will create: <strong>${esc(summary.last_tarot_planet || "unknown")}</strong></span>`);
  // }
  if (!hints.length) return "";
  return `<div class="table-hints">${hints.join("")}</div>`;
}

function confidenceHtml(confidence) {
  const conf = Math.min(100, Math.max(0, Number(confidence || 0) * 100));
  const label = conf >= 1 ? conf.toFixed(1) + "%" : conf.toFixed(2) + "%";
  return `<div class="rec-confidence">
    <span class="rec-conf-text">Confidence ${esc(label)}</span>
    <span class="conf-track"><span class="conf-fill" style="width:${conf}%"></span></span>
  </div>`;
}

function recCardHtml(rec, action, confidence, role, kicker, refresh) {
  const tone = actionToneForRec(rec, action, role);
  const refreshBtn = refresh
    ? `<button type="button" class="rec-refresh" data-action="ask" title="Refresh recommendation" aria-label="Refresh recommendation" ${S.busy.ask ? "disabled" : ""}>↻</button>`
		: "";
  // <span class="rec-kicker">${esc(kicker)}</span>
  return `<div class="rec-card rec-${role} tone-${tone}">
    <div class="rec-head">

      ${refreshBtn}
    </div>
    <div class="rec-main-label">${esc(action.label)}</div>
    ${actionOrderHtml(action)}
    ${confidenceHtml(confidence)}
  </div>`;
}

function recBoxHtml(rec, dash) {
  if (!rec) return "";
  const primary = rec.action;
  const alt = rec.alternate_action;
  const handOrderChanged = S.recHandKey != null && handOrderKey(S.state) !== S.recHandKey;
  const jokerOrderChanged = S.recJokerKey != null && jokerOrderKey(S.state) !== S.recJokerKey;
  const needsRefresh = (action) =>
    ((isHandPlayAction(action) || action.action === "REORDER_HAND") && handOrderChanged) || (action.action === "REORDER_JOKERS" && jokerOrderChanged);
  const primaryHtml = recCardHtml(rec, primary, rec.confidence, "primary", "Recommended", needsRefresh(primary));
  const altHtml = alt
    ? recCardHtml(rec, alt.action, alt.confidence, "alt", "Alternative", needsRefresh(alt.action))
    : "";
  const ms = Number(rec.inference_ms);
  const inferTime = Number.isFinite(ms)
    ? `<div class="infer-time">inference time: ${(ms / 1000).toFixed(3)} s</div>`
    : "";
  return `<div class="recommendation-box ${alt ? "has-alt" : ""}">
    <div class="rec-cards">${primaryHtml}${altHtml}</div>
    ${inferTime}
  </div>`;
}

function shopControlHtml(label, detail, tone) {
  return `<div class="shop-control ${tone ? "tone-" + tone : ""}">
    <div class="shop-control-label">${esc(label)}</div>
    ${detail ? `<div class="shop-control-detail">${esc(detail)}</div>` : ""}
  </div>`;
}

function shopBoardHtml(summary, rec) {
  const rerollTone = actionToneFor(rec, ["REROLL"]);
  const nextTone = actionToneFor(rec, ["END_SHOP"]);
  const reroll = summary.reroll_cost !== undefined && summary.reroll_cost !== null ? `$${summary.reroll_cost}` : "";
  return `<div class="shop-layout">
    <div class="shop-top">
      <div class="shop-controls">
        ${shopControlHtml("Next Round", "", nextTone)}
        ${shopControlHtml("Reroll", reroll, rerollTone)}
      </div>
      <div class="shop-shelf">
        ${entityRowHtml("Shop", "shop", summary.shop, rec, { emptyText: "Nothing for sale" })}
      </div>
    </div>
    <div class="shop-bottom">
      <div class="shop-voucher">${entityRowHtml("Voucher", "vouchers", summary.vouchers, rec, { emptyText: "No voucher" })}</div>
      <div class="shop-packs">${entityRowHtml("Booster packs", "boosters", summary.boosters, rec, { emptyText: "No packs" })}</div>
    </div>
  </div>`;
}

function playAreaBodyHtml(summary, visible) {
  const phase = summary.phase || "";
  if (phase === "shop") return shopBoardHtml(summary, visible);
  if (phase.endsWith("_pack")) {
    return `<div class="pack-layout">
      ${handRowHtml(summary, visible)}
      ${entityRowHtml("Pack", "pack", summary.pack, visible)}
    </div>`;
  }
  if (phase === "blind_select") {
    return `<div class="center-note"><strong>${esc(summary.blind || "Blind select")}</strong></div>`;
  }
  if (phase === "round_eval") {
    return `<div class="center-note"><strong>Round complete</strong></div>`;
  }
  if (phase === "win_screen") {
    return `<div class="center-note"><strong>Run won</strong><div class="small muted" style="margin-top:8px">Press Endless Mode in Balatro, or enable “Goes into endless” under Auto.</div></div>`;
  }
  if (phase === "game_over") {
    return `<div class="center-note"><strong>Game over</strong><div class="small muted" style="margin-top:8px">Start a new run in Balatro, or enable “Starts new runs” under Auto.</div></div>`;
  }
  return handRowHtml(summary, visible);
}

function playLayoutHtml(summary, rec) {
  const visible = visibleRecommendation(rec, summary);
  return `<div class="play-layout">
    <div class="play-main">
      <div class="play-area">
        <div class="play-top">
          ${jokersRowHtml(summary, visible)}
          ${entityRowHtml("Consumables", "consumables", summary.consumables, visible)}
        </div>
        <div class="play-middle">${playAreaBodyHtml(summary, visible)}</div>
        <div class="play-hints">${tableHintsHtml(summary)}</div>
      </div>
      <div class="rec-area">${recBoxHtml(visible, S.dashboard)}</div>
    </div>
    ${metaBoxHtml(summary)}
  </div>`;
}

function autoplayStatusHtml() {
  if ((S.playMode || "ask") !== "play") return "";
  const st = S.autoplay || {};
  const history = Array.isArray(st.history) ? st.history : [];
  const autoOn = !!(S.autoplay && S.autoplay.auto);
  const running = !!(S.autoplay && S.autoplay.auto_running);
  const rawMsg = st.message || "";
  let cls = "idle";
  let msg = "";
  if (st.last_error) {
    cls = "bad";
    msg = "Stopped";
  } else if (st.status === "playing" || st.status === "thinking") {
    cls = "active";
    if (st.status === "processing" || st.status === "thinking") msg = "Thinking…";
    else if (/waiting for game to settle/i.test(rawMsg)) msg = "Waiting for game to settle";
    else msg = "Playing…";
  } else if (st.status === "waiting") {
    if (/next move in/i.test(rawMsg)) {
      cls = "delay";
      msg = rawMsg;
    } else {
      cls = "idle";
      msg = "Waiting for game state";
    }
  } else if (st.status === "stopped") {
    cls = "idle";
    msg = "Stopped";
  } else if (st.status === "thinking") {
    cls = "active";
    msg = "Thinking…";
  }
  if (!msg) msg = running ? "Auto-play running" : "Ready";
  const count = st.action_count ? `${st.action_count} move${st.action_count === 1 ? "" : "s"}` : "";
  const list =
    S.historyOpen && history.length
      ? `<div class="autoplay-history">${history
          .slice()
          .reverse()
          .map((m) => {
            const label = typeof m === "string" ? m : m.label;
            const context = typeof m === "string" ? "" : m.context;
            return `<div class="history-item"><span class="history-label">${esc(label)}</span>${context ? `<span class="history-context">${esc(context)}</span>` : ""}</div>`;
          })
          .join("")}</div>`
      : "";
  const historyAttrs = history.length ? ` data-action="toggleHistory" role="button" tabindex="0" title="Show played moves"` : "";
  return `<div class="autoplay-strip ${esc(cls)}"${historyAttrs}><span class="dot"></span><span class="strip-msg">${esc(msg)}</span>${count ? `<span class="autoplay-count">${esc(count)}</span>` : ""}${list}</div>`;
}

function playTopbarHtml(dash) {
  const isMac = dash.paths && (dash.paths.platform === "mac_os" || dash.paths.platform === "macos");
  const showModeSwitch = installedSupportsActions(dash);
  const playMode = showModeSwitch ? S.playMode || "ask" : "ask";
  const autoplay = S.autoplay || {};
  const canAct = !!(S.state && S.state.can_act);
  const roundEval = isRoundEvalState(S.state);
  const controlScreen = isControlScreenState(S.state);
  const modeSwitch = showModeSwitch
    ? `<div class="mode-switch" role="group" aria-label="Play mode">
    <button type="button" class="${playMode === "ask" ? "active" : ""}" data-action="setPlayMode" data-mode="ask" title="Advisor only — never acts in the game">Advise</button>
    <button type="button" class="${playMode === "play" ? "active" : ""}${canAct ? "" : " needs-mod"}" data-action="setPlayMode" data-mode="play" title="${canAct ? "Let the selected model execute the recommended move" : esc(actionCapabilityNotice(S.state))}">Play</button>
  </div>`
    : "";

  const autoOn = !!autoplay.auto;
  const autoRunning = !!autoplay.auto_running;
  const capabilityNotice = canAct ? "" : actionCapabilityNotice(S.state);
  let primaryBtn = "";
  if (playMode === "play") {
    if (autoOn && autoRunning) {
      primaryBtn = `<button class="primary ask-btn stop-btn" data-action="stopAutoplay" title="Stop auto-play (stays in Play mode)">STOP</button>`;
    } else if (autoOn) {
      const title = !canAct ? capabilityNotice : "Start Auto-play";
      primaryBtn = `<button class="primary ask-btn play-btn ${canAct ? "" : "auto-mode"}" data-action="startAutoplay" title="${esc(title)}" ${!canAct || S.busy.play ? "disabled" : ""}>Start auto-play</button>`;
    } else {
      const title = !canAct
        ? capabilityNotice
        : controlScreen
          ? "Use the game screen or the Auto options"
          : roundEval
            ? "Cash out the round"
            : "Let the selected model make this move";
      primaryBtn = `<button class="primary ask-btn play-btn ${canAct ? "" : "auto-mode"}" data-action="playMove" title="${esc(title)}" ${!canAct || S.busy.play || controlScreen ? "disabled" : ""}>Play next move</button>`;
    }
  } else {
    const askLabel = S.busy.ask ? "Thinking…" : controlScreen ? "No moves" : roundEval ? "Cash out in Balatro" : "Ask";
    const askTitle = controlScreen
      ? "No model recommendation is available on this screen"
      : roundEval
        ? "Round complete — press Cash Out in Balatro to continue"
        : S.autoAsk
          ? "Auto is on — the model updates automatically. Click to refresh manually."
          : "Ask the selected model for a recommendation";
    primaryBtn = `<button class="primary ask-btn ${S.autoAsk ? "auto-mode" : ""}" data-action="ask" title="${askTitle}" ${S.busy.ask || roundEval || controlScreen ? "disabled" : ""}>${askLabel}</button>`;
  }
  const autoChecked = playMode === "play" ? !!autoplay.auto : !!S.autoAsk;
  const autoTitle = playMode === "play"
    ? "Automatically play each next move when the game settles"
    : "Run inference automatically whenever the game state changes";
  const delay = Number(autoplay.auto_delay_ms ?? 1200);
  const autoSettings = playMode === "play" && autoOn
    ? `<div class="auto-settings-wrap">
        <button type="button" class="auto-settings-btn ${S.autoSettingsOpen ? "active" : ""}" data-action="toggleAutoSettings" title="Auto-play settings" aria-label="Auto-play settings" aria-expanded="${S.autoSettingsOpen ? "true" : "false"}">⚙</button>
        ${S.autoSettingsOpen ? `<div class="auto-settings-popover" role="dialog" aria-label="Auto-play settings">
          <label class="check-row tiny-check" title="Show the recommendation before Auto plays each move">
            <input type="checkbox" ${S.preview ? "checked" : ""} onchange="barlo.togglePreview(this.checked)" />
            <span>Preview</span>
          </label>
          <label class="auto-delay" title="Delay between automatic moves">
            <span class="auto-delay-label">Delay</span>
            <input type="range" min="0" max="5000" step="100" value="${esc(delay)}" oninput="barlo.previewAutoDelay(this.value)" onchange="barlo.setAutoDelay(this.value)" />
            <span class="auto-delay-value">${(delay / 1000).toFixed(1)}s</span>
          </label>
          <label class="check-row tiny-check" title="Automatically enter Endless Mode after winning the run">
            <input type="checkbox" ${autoplay.goes_into_endless ? "checked" : ""} onchange="barlo.toggleAutoRunOption('goesIntoEndless', this.checked)" />
            <span>Goes into endless</span>
          </label>
          <label class="check-row tiny-check" title="Automatically start a new run on the same deck/stake after game over">
            <input type="checkbox" ${autoplay.start_new_runs ? "checked" : ""} onchange="barlo.toggleAutoRunOption('startNewRuns', this.checked)" />
            <span>Starts new runs</span>
          </label>
        </div>` : ""}
      </div>`
    : "";
  return `<div class="play-topbar">
    <div class="play-topbar-left">
      ${renderModelSelector(dash)}
      ${modeSwitch}
      ${isMac ? `<button class="secondary launch-btn" data-action="launchGameLovely">Launch Balatro (Lovely)</button>` : ""}
    </div>
    <div class="play-topbar-right">
      ${primaryBtn}
      <label class="toggle-inline" title="${autoTitle}">
        <input type="checkbox" ${autoChecked ? "checked" : ""} onchange="barlo.toggleAutoAsk(this.checked)" />
        <span>Auto</span>
      </label>
      ${autoSettings}
    </div>
  </div>`;
}

function helperSetupInfo(dash) {
  const hs = (dash && dash.helper_setup) || {};
  const health = dash && dash.mod_health;
  let phase = hs.phase || (health && health.installed ? "ready" : "idle");
  if (phase === "no_game" && dash && dash.paths) phase = "idle";
  return {
    phase,
    needs_restart: !!hs.needs_restart,
    auto: hs.auto !== false,
    suppressed: !!hs.suppressed,
    error_kind: hs.error_kind || null,
    message: hs.message || null,
    error: hs.error || null,
    report: hs.report || null,
  };
}

const CLIENT_BRIDGE_MOD_LINE =
  "In order for the Barlo Client to read your game and play for you, it needs the Client Bridge Mod, a small mod that lets the Barlo Client read and interact with the game. It uses Lovely, the standard Balatro mod loader. If you already have Lovely (e.g. if you already have other mods through Steamodded), your existing Lovely install will be reused.";

function helperSetupCardHtml(dash) {
  const hs = helperSetupInfo(dash);
  const paths = dash.paths;
  const installing = hs.phase === "installing";
  if (installing) {
    return `
      <div class="card">
        <div class="row spread">
          <div>
            <h2 style="margin-bottom:4px">Setting up Client Bridge Mod…</h2>
            <div class="mono muted">${esc(paths.game_dir)}</div>
          </div>
          <span class="badge gold">Setting up</span>
        </div>
        <p class="sub small" style="margin-top:12px">Adding the Lovely loader and the Client Bridge Mod to your Balatro folder. Backups are kept and uninstalling restores everything.</p>
        <p class="sub small">${esc(CLIENT_BRIDGE_MOD_LINE)}</p>
        <div class="row" style="margin-top:12px">
          <button class="ghost" data-action="tab" data-tab="setup">Details</button>
        </div>
      </div>`;
  }
  if (hs.phase === "error") {
    return `
      <div class="card">
        <div class="row spread">
          <div>
            <h2 style="margin-bottom:4px">Client Bridge Mod needs attention</h2>
            <div class="mono muted">${esc(paths.game_dir)}</div>
          </div>
          <span class="badge bad">Needs attention</span>
        </div>
        <div class="banner bad" style="margin-top:12px">${esc(hs.message || "Couldn't set up the Client Bridge Mod.")}</div>
        ${hs.error ? `<details style="margin-bottom:12px"><summary>Details</summary><pre class="logs">${esc(hs.error)}</pre></details>` : ""}
        <div class="row">
          <button class="primary" data-action="installMod" ${S.busy.install ? "disabled" : ""}>${S.busy.install ? "Retrying…" : "Retry"}</button>
          <button class="ghost" data-action="tab" data-tab="setup">Setup</button>
        </div>
      </div>`;
  }
  return `
    <div class="card">
      <div class="row spread">
        <div>
          <h2 style="margin-bottom:4px">Client Bridge Mod is not installed</h2>
          <div class="mono muted">${esc(paths.game_dir)}</div>
        </div>
        <span class="badge warn">Not installed</span>
      </div>
      <p class="sub small" style="margin-top:12px">Barlo needs the Client Bridge Mod to read your game.</p>
      <p class="sub small">${esc(CLIENT_BRIDGE_MOD_LINE)}</p>
      <div class="row" style="margin-top:12px">
        <button class="primary" data-action="installMod" ${S.busy.install ? "disabled" : ""}>${S.busy.install ? "Installing…" : "Set up Client Bridge Mod"}</button>
        <button class="ghost" data-action="tab" data-tab="setup">Details</button>
      </div>
    </div>`;
}

function playView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  if (!dash.paths) return onboardingHtml();
  const hs = helperSetupInfo(dash);
  if (hs.phase !== "ready") return helperSetupCardHtml(dash);

  const state = S.state;
  const summary = state && state.summary;
  const rec = S.recommendation;
  let html = playTopbarHtml(dash);
  if (hs.needs_restart) {
    html += `<div class="banner warn">Restart Balatro completely (close and reopen it) so the new Client Bridge Mod loads.</div>`;
  }
  html += autoplayStatusHtml();

  if (!summary) {
    const status = state ? state.status : "waiting";
    let title = "Waiting for Balatro";
    if (status === "error" || status === "missing") title = "Waiting for game state";
    else if (status === "no_game") title = "Balatro not found";
    return `${html}<div class="play-layout">
      <div class="play-main">
        <div class="play-area">
          <div class="center-note"><strong>${esc(title)}</strong></div>
        </div>
        <div class="rec-area"></div>
      </div>
      ${metaBoxHtml(null)}
    </div>`;
  }

  const recCurrent = rec && S.recKey === decisionKey(state);
  const showRec = S.playMode !== "play" || previewActive();
  return html + playLayoutHtml(summary, recCurrent && showRec ? rec : null);
}

function configValue(v) {
  return v;
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

function renderSidebar() {
  const app = document.getElementById("app");
  if (app) app.classList.toggle("sidebar-collapsed", !!S.sidebarCollapsed);
  const toggle = document.getElementById("sidebar-toggle");
  if (toggle) {
    const ico = toggle.querySelector(".toggle-ico");
    const label = toggle.querySelector(".toggle-label");
    if (ico) ico.textContent = S.sidebarCollapsed ? "»" : "«";
    if (label) label.textContent = S.sidebarCollapsed ? "" : "Hide";
    toggle.title = S.sidebarCollapsed ? "Expand sidebar" : "Minimize sidebar";
  }
  const nav = document.getElementById("nav");
  const tabs = [
    ["play", "▶", "Play"],
    ["models", "▤", "Models"],
    ["setup", "≡", "Setup"],
  ];
  const navHtml = tabs
    .map(
      ([id, ico, label]) =>
        `<button data-action="tab" data-tab="${id}" class="${S.tab === id ? "active" : ""}" title="${label}"><span class="ico">${ico}</span><span class="nav-label">${label}</span></button>`
    )
    .join("");
  // Only touch the nav DOM when its HTML changes; replacing the buttons on
  // every poll can swallow the first click.
  if (nav.dataset.html !== navHtml) {
    nav.innerHTML = navHtml;
    nav.dataset.html = navHtml;
  }

}

function appUpdateBannerHtml() {
  const au = (S.dashboard && S.dashboard.app_update) || null;
  if (!au) return "";
  const progress = S.appUpdateProgress || au.progress;
  if (au.installed_version) {
    return `<div class="update-banner">
      <div>
        <div class="title">Barlo Client v${esc(au.installed_version)} installed</div>
        <div class="small muted">Restart Barlo to use the new version.</div>
      </div>
      <div class="row"><button class="primary" data-action="restartApp">Restart Barlo</button></div>
    </div>`;
  }
  if (au.installing) {
    const total = progress && progress.total ? Number(progress.total) : 0;
    const done = progress && progress.downloaded ? Number(progress.downloaded) : 0;
    const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
    const suffix = total ? " / " + fmtBytes(total) + ` (${pct}%)` : "";
    return `<div class="update-banner">
      <div style="flex:1;min-width:200px">
        <div class="title">Downloading Barlo Client update${au.available ? " v" + esc(au.available.version) : ""}…</div>
        <div class="progress" style="margin-top:8px"><div style="width:${pct}%"></div></div>
        <div class="small muted">${esc(fmtBytes(done))}${esc(suffix)}</div>
      </div>
    </div>`;
  }
  const avail = au.available;
  if (!avail) return "";
  if (au.dismissed_version && au.dismissed_version === avail.version) return "";
  const notes = avail.notes ? `<div class="small muted">${esc(String(avail.notes).slice(0, 240))}</div>` : "";
  return `<div class="update-banner">
    <div>
      <div class="title">Barlo Client v${esc(avail.version)} is available</div>
      <div class="small muted">You have v${esc(avail.current_version)}.</div>
      ${notes}
    </div>
    <div class="row">
      <button class="primary" data-action="installAppUpdate" ${S.busy.updateInstall ? "disabled" : ""}>Download &amp; install</button>
      <button class="ghost" data-action="dismissAppUpdate">Later</button>
    </div>
  </div>`;
}

function renderUpdates() {
  const root = document.getElementById("update-root");
  const updates = (S.dashboard && S.dashboard.pending_updates) || [];
  const modelBanners = updates
    .map(
      (u) => `
      <div class="update-banner">
        <div>
          <div class="title">New model available: ${esc(u.display_name)}</div>
          <div class="small muted">Revision ${esc(shortRev(u.previous_revision))} → ${esc(shortRev(u.revision))}${u.headline ? " · " + esc(u.headline) : ""}</div>
        </div>
        <div class="row">
          <button class="primary" data-action="downloadUpdate" data-model="${esc(u.model_id)}">Download</button>
          <button class="ghost" data-action="dismissUpdate" data-model="${esc(u.model_id)}">Later</button>
        </div>
      </div>`
    )
    .join("");
  const html = appUpdateBannerHtml() + modelBanners;
  if (root.dataset.html !== html) {
    root.innerHTML = html;
    root.dataset.html = html;
  }
}

function onboardingHtml() {
  return `
    <div class="page-head"><div><h1>Set up Barlo</h1><p class="sub">Find your Balatro folder once. Barlo sets up the Client Bridge Mod automatically; nothing needs a terminal or admin rights.</p></div></div>
    <div class="panel-grid">
      <div class="card">
        <h2>Find Balatro</h2>
        <p class="sub small">We couldn't find the game automatically. Pick the folder that contains <strong>Balatro.exe</strong> (Windows/Linux) or <strong>Balatro.app</strong> (macOS).</p>
        <div class="row">
          <button class="primary" data-action="browseFolder">Browse for folder…</button>
          <button class="secondary" data-action="autoDetect">Try auto-detect</button>
        </div>
        <div class="form-row" style="margin-top:14px">
          <input id="manual-path" type="text" placeholder="Balatro folder path" style="flex:1;min-width:220px" value="${esc(S.manualPath)}" />
          <button class="secondary" data-action="setGamePath">Use this folder</button>
        </div>
        ${S.busy.paths ? '<div class="muted small">Checking folder…</div>' : ""}
      </div>
      <div class="card">
        <h2>Automatic setup</h2>
        <p class="sub small">Once Balatro is found, the Barlo Client adds the Lovely loader and Client Bridge Mod automatically.</p>
        <p class="sub small">${esc(CLIENT_BRIDGE_MOD_LINE)}</p>
        <p class="small muted" style="margin-top:12px">No Balatro? You can still browse models in Models.</p>
      </div>
    </div>`;
}

function modelSelectLabel(m) {
  const name = modelDisplayName(m);
  if (name && name !== m.id) return name;
  const slug = String(m.id || "").replace(/[-_]+/g, " ").trim();
  return slug ? slug.replace(/\b\w/g, (c) => c.toUpperCase()) : "Model";
}

function renderModelSelector(dash) {
  const options = [];
  for (const m of dash.models || []) {
    for (const r of m.installed_revisions || []) {
      options.push({ modelId: m.id, revision: r.revision, sha256: r.sha256 || "", label: modelSelectLabel(m), display: m.display_name || m.id });
    }
  }
  if (!options.length) {
    return `<div class="model-picker-wrap"><div class="model-picker model-picker-empty"><span class="model-picker-value">No model installed</span><button class="secondary" data-action="goModels">Models</button></div></div>`;
  }
  const currentId = dash.selected_model;
  const currentRev = dash.selected_revision;
  const labelCounts = {};
  for (const o of options) labelCounts[o.label] = (labelCounts[o.label] || 0) + 1;
  const labelOf = (o) => `${o.label}${labelCounts[o.label] > 1 ? ` (${shortRev(o.revision)})` : ""}`;
  const current = options.find((o) => o.modelId === currentId && o.revision === currentRev) || options[0];
  const open = !!S.modelMenuOpen;
  const menu = open
    ? `<div class="model-menu" role="menu">
        ${options
          .map((o) => {
            const selected = o.modelId === currentId && o.revision === currentRev;
            const title = `${o.display} · revision ${o.revision}${o.sha256 ? ` · sha256 ${o.sha256}` : ""}`;
            return `<button type="button" class="model-option ${selected ? "selected" : ""}" role="menuitem" data-action="selectModelOption" data-model="${esc(o.modelId)}" data-revision="${esc(o.revision)}" title="${esc(title)}">
              <span class="model-option-check">${selected ? "✓" : ""}</span>
              <span class="model-option-name">${esc(labelOf(o))}</span>
            </button>`;
          })
          .join("")}
      </div>`
    : "";
  return `<div class="model-picker-wrap">
    <button type="button" class="model-picker" data-action="toggleModelMenu" aria-expanded="${open}" title="Choose model">
      <span class="model-picker-value">${esc(labelOf(current))}</span>
      <span class="model-picker-chevron">▾</span>
    </button>
    ${menu}
  </div>`;
}

const DECK_ORDER = [
  ["red", "Red"],
  ["blue", "Blue"],
  ["yellow", "Yellow"],
  ["green", "Green"],
  ["black", "Black"],
  ["magic", "Magic"],
  ["nebula", "Nebula"],
  ["ghost", "Ghost"],
  ["abandoned", "Abandoned"],
  ["checkered", "Checkered"],
  ["zodiac", "Zodiac"],
  ["painted", "Painted"],
  ["anaglyph", "Anaglyph"],
  ["plasma", "Plasma"],
  ["erratic", "Erratic"],
];

function fmtPct(v) {
  return (v * 100).toFixed(1) + "%";
}

function deckDisplay(key) {
  const found = DECK_ORDER.find(([k]) => k === key);
  return found ? found[1] : String(key || "").replace(/^b_/, "").replace(/^./, (c) => c.toUpperCase());
}

function modelDisplayName(m) {
  return String(m.display_name || m.id).split(" — ")[0].trim();
}

function modelDeckKey(m) {
  if (Array.isArray(m.decks) && m.decks.length === 1) return String(m.decks[0]).replace(/^b_/, "");
  return null;
}

function modelDeckLabel(m) {
  if (m.role === "generalist" || m.role === "community") return "";
  const key = modelDeckKey(m);
  if (key) return `${deckDisplay(key)} deck`;
  if (m.decks === "all") return "All decks";
  return "";
}

function isGeneralistModel(m) {
  if (!m) return false;
  if (m.role === "generalist") return true;
  return m.role === "community" && (m.decks === "all" || (Array.isArray(m.decks) && m.decks.length > 1));
}

function fmtRate(v) {
  return v != null && Number.isFinite(Number(v)) ? fmtPct(Number(v)) : "no data";
}

function benchDeckRate(bench, stake, deck) {
  if (!bench) return null;
  const map = stake === "gold" ? bench.gold_by_deck : bench.white_by_deck;
  if (map && map[deck] != null) return map[deck];
  if (bench.deck === deck) {
    const key = stake === "gold" ? "gold_win_rate" : "white_win_rate";
    if (bench[key] != null) return bench[key];
  }
  return null;
}

function benchOverallRate(bench, stake) {
  if (!bench) return null;
  const key = stake === "gold" ? "gold_win_rate" : "white_win_rate";
  return bench[key] != null ? bench[key] : null;
}

const COMING_SOON_MODELS = [
  {
    id: "solver_v4",
    display_name: "solver_v4",
    description: "Community model by aermjue: Gold Stake Balatro AI (V4.1 4-architecture ensemble + chance-tree search). Coming soon.",
    author: "aermjue",
    author_url: "https://github.com/aermjue/balatro-gold-stake-ai",
    hf_card_url: "https://github.com/aermjue/balatro-gold-stake-ai",
    role: "community",
    decks: ["b_yellow"],
    stakes: [8],
    downloadable: false,
    coming_soon: true,
    unavailable_reason: null,
    installed: false,
    selected: false,
    installed_revisions: [],
    benchmarks: { deck: "yellow", gold_win_rate: 0.6175 },
    claims: {
      title: "Win rate — Yellow deck / Gold stake",
      columns: ["Version", "400-seed blind", "100-game live", "Shop latency"],
      rows: [
        { top: true, cells: ["solver_v4 (included champion)", "247 / 400 (61.75%)", "66 / 100 (66.00%)", "188 ms live"] },
        { divider: true },
        { cells: ["V4-Iter1 + W16", "237 / 400 (59.25%)", "—", "356 ms"] },
        { cells: ["V3-Iter2 (Policy + GRPO)", "229 / 400 (57.25%)", "70 / 100 (70.0%)", "119 ms"] },
        { cells: ["V2 Champ (1-step ValueNet)", "203 / 400 (50.75%)", "—", "105 ms"] },
      ],
      note: "Author-reported on Yellow Deck at Gold Stake (unseeded); 100-game live 95% Wilson CI 56.28–74.54%. Not independently reproduced by Barlo.",
    },
  },
];

function modelGoldWinRate(m) {
  const bench = (m && m.benchmarks) || null;
  if (!bench) return null;
  const direct = benchOverallRate(bench, "gold");
  if (direct != null && Number.isFinite(Number(direct))) return Number(direct);
  if (bench.gold_by_deck && typeof bench.gold_by_deck === "object") {
    const vals = Object.values(bench.gold_by_deck).map(Number).filter(Number.isFinite);
    if (vals.length) return vals.reduce((a, b) => a + b, 0) / vals.length;
  }
  return null;
}

function compareModelCards(a, b) {
  const ac = !!(a && a.coming_soon);
  const bc = !!(b && b.coming_soon);
  if (ac !== bc) return ac ? 1 : -1;
  const ar = modelGoldWinRate(a);
  const br = modelGoldWinRate(b);
  if (ar == null && br != null) return 1;
  if (ar != null && br == null) return -1;
  if (ar != null && br != null && ar !== br) return br - ar;
  return modelDisplayName(a).localeCompare(modelDisplayName(b));
}

function modelClaimsHtml(m) {
  const claims = m.claims;
  if (!claims || !claims.columns || !claims.rows) return "";
  const cols = claims.columns;
  const rows = claims.rows
    .map((row) => {
      if (row.divider) return `<tr class="bench-divider"><td colspan="${cols.length}"></td></tr>`;
      const cells = (row.cells || [])
        .map((cell, i) => (i === cols.length - 1 ? `<td>${esc(cell)}</td>` : `<td>${esc(cell)}</td>`))
        .join("");
      return `<tr class="${row.top ? "bench-top" : ""}">${cells}</tr>`;
    })
    .join("");
  const head = cols.map((c) => `<th>${esc(c)}</th>`).join("");
  return `<div class="model-info">
    <h3>${esc(claims.title || "Win rate")}</h3>
    <table class="info-table"><thead><tr>${head}</tr></thead><tbody>
      ${rows}
    </tbody></table>
    ${claims.note ? `<div class="small muted" style="margin-top:6px">${esc(claims.note)}</div>` : ""}
  </div>`;
}

function modelInfoHtml(m) {
  if (m.claims) return modelClaimsHtml(m);
  const bench = m.benchmarks || null;
  const models = (S.dashboard && S.dashboard.models) || [];
  if (isGeneralistModel(m)) {
    const rows = DECK_ORDER.map(
      ([key, label]) => `<tr><td>${esc(label)}</td><td>${fmtRate(benchDeckRate(bench, "white", key))}</td><td>${fmtRate(benchDeckRate(bench, "gold", key))}</td></tr>`
    ).join("");
    return `<div class="model-info">
      <h3>Win rate by deck</h3>
      <table class="info-table"><thead><tr><th>Deck</th><th>White</th><th>Gold</th></tr></thead><tbody>
        <tr class="bench-top"><td>All decks</td><td>${fmtRate(benchOverallRate(bench, "white"))}</td><td>${fmtRate(benchOverallRate(bench, "gold"))}</td></tr>
        <tr class="bench-divider"><td colspan="3"></td></tr>
        ${rows}
      </tbody></table>
    </div>`;
  }

  const deck = (bench && bench.deck) || modelDeckKey(m);
  const generalists = models.filter(isGeneralistModel);
  const topRow = `<tr class="bench-top"><td>${esc(modelDisplayName(m))}</td><td>${fmtRate(benchDeckRate(bench, "white", deck))}</td><td>${fmtRate(benchDeckRate(bench, "gold", deck))}</td></tr>`;
  const generalRows = generalists
    .map(
      (g) => `<tr><td>${esc(modelDisplayName(g))}</td><td>${fmtRate(benchDeckRate(g.benchmarks, "white", deck))}</td><td>${fmtRate(benchDeckRate(g.benchmarks, "gold", deck))}</td></tr>`
    )
    .join("");
  return `<div class="model-info">
    <h3>Win rate — ${esc(deckDisplay(deck))} deck</h3>
    <table class="info-table"><thead><tr><th>Model</th><th>White</th><th>Gold</th></tr></thead><tbody>
      ${topRow}
      <tr class="bench-divider"><td colspan="3"></td></tr>
      ${generalRows}
    </tbody></table>
  </div>`;
}
function modelCardHtml(m) {
  const revisions = m.installed_revisions || [];
  const hasInstalled = revisions.length > 0;
  const exactInstalled = revisions.some((r) => r.revision === m.revision);
  const dl = S.downloads[m.id];
  const busy = !!S.busy["dl:" + m.id];
  const pct = dl && dl.total > 0 ? Math.min(100, Math.round((dl.downloaded / dl.total) * 100)) : 0;
  const downloadSize = fmtBytes(m.safetensors_bytes ?? (revisions[0] ? revisions[0].bytes : null));
  let downloadBtn = "";
  if (busy) {
    downloadBtn = `<button class="danger" data-action="cancelDownload" data-model="${esc(m.id)}">Cancel download</button><span class="muted small">${pct}%${dl && dl.total ? ` · ${fmtBytes(dl.downloaded)} / ${fmtBytes(dl.total)}` : " · starting…"}</span>`;
  } else if (m.coming_soon) {
    downloadBtn = `<button class="secondary" disabled>Coming soon</button>`;
  } else if (m.downloadable && (!hasInstalled || !exactInstalled)) {
    downloadBtn = `<button class="primary" data-action="downloadModel" data-model="${esc(m.id)}">${hasInstalled ? "Update" : "Download"} (${esc(downloadSize)})</button>`;
  } else if (!m.downloadable && m.unavailable_reason && /Barlo Client|unsupported/i.test(m.unavailable_reason)) {
    downloadBtn = `<button class="secondary" disabled title="${esc(m.unavailable_reason)}">Update Barlo Client required</button>`;
  } else if (hasInstalled) {
    downloadBtn = `<button class="secondary" disabled>Downloaded</button>`;
  } else {
    downloadBtn = `<button class="secondary" disabled title="${esc(m.unavailable_reason || "")}">Unavailable</button>`;
  }
  const deckLabel = modelDeckLabel(m);
  const authorLine = m.author && m.author_url
    ? `<div class="small muted">Made by <a href="${esc(m.author_url)}" data-action="openCard" data-url="${esc(m.author_url)}">${esc(m.author)}</a></div>`
    : "";
  const goldRate = modelGoldWinRate(m);
  return `<div class="card model-card">
    <div class="head">
      <div class="name">${esc(modelDisplayName(m))}${deckLabel ? ` <span class="muted small">(${esc(deckLabel)})</span>` : ""}</div>
      <div class="model-card-side">
        ${authorLine}
        <div class="model-winrate-box">All-deck gold stake winrate: <strong>${fmtRate(goldRate)}</strong></div>
      </div>
    </div>
    <div class="actions">
      ${downloadBtn}
      ${m.hf_card_url ? `<button class="ghost" data-action="openCard" data-url="${esc(m.hf_card_url)}">Model card</button>` : ""}
      <button class="secondary" data-action="toggleModelInfo" data-model="${esc(m.id)}">Info</button>
      ${hasInstalled ? `<button class="danger" data-action="deleteModel" data-model="${esc(m.id)}" data-name="${esc(modelDisplayName(m))}" data-revisions="${esc(revisions.map((r) => r.revision).join(","))}">Delete</button>` : ""}
    </div>
    ${busy ? `<div class="progress"><div style="width:${pct}%"></div></div>` : ""}
    ${!m.downloadable && m.unavailable_reason ? `<div class="small muted" style="margin-top:10px">${esc(m.unavailable_reason)}${hasInstalled ? " Your installed revision stays active and usable." : ""}</div>` : ""}
    ${S.modelInfo === m.id ? modelInfoHtml(m) : ""}
  </div>`;
}

function modelsView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  let html = `<div class="page-head">
    <div><h1>Models</h1></div>
    <div class="row">
      <button class="secondary" data-action="importLocalModel" ${S.busy.import ? "disabled" : ""}>${S.busy.import ? "Importing…" : "Import local model folder…"}</button>
      <button class="secondary" data-action="refreshRegistry" ${S.busy.registry ? "disabled" : ""}>${S.busy.registry ? "Refreshing…" : "Refresh list"}</button>
    </div>
  </div>`;
  html += `<div class="small muted" style="margin:-8px 0 14px">Models folder: <span class="mono">${esc((S.info && S.info.models_dir) || "")}</span></div>`;
  if (dash.registry_offline) {
    html += `<div class="banner info">You're offline, showing the last saved model list.</div>`;
  }
  if (!dash.models.length) {
    html += `<div class="card"><h2>No models yet</h2><p class="sub small">The model list hasn't loaded. Press “Refresh list” when you're online.</p></div>`;
    return html;
  }
  const placeholders = COMING_SOON_MODELS.filter(
    (p) => !dash.models.some((m) => m.id === p.id)
  );
  const allModels = dash.models.concat(placeholders);
  const general = allModels.find((m) => m.role === "generalist")
    || allModels.find((m) => m.role !== "community")
    || allModels[0];
  const community = allModels.filter((m) => m.role === "community");
  const specialists = allModels
    .filter((m) => m.id !== general.id && m.role !== "community")
    .slice()
    .sort(compareModelCards);
  const mainModels = [];
  if (general) mainModels.push(general);
  for (const m of community) {
    if (!mainModels.includes(m)) mainModels.push(m);
  }
  mainModels.sort(compareModelCards);
  html += mainModels.map(modelCardHtml).join("");
  if (specialists.length) {
    html += `<div class="card per-deck-card">
      <div class="row spread">
        <h2 style="margin:0">Per deck models</h2>
        <button class="secondary" data-action="togglePerDeck">${S.showPerDeck ? "Hide" : "Show"}</button>
      </div>
      ${S.showPerDeck ? `<div class="per-deck-list">${specialists.map(modelCardHtml).join("")}</div>` : ""}
    </div>`;
  }
  return html;
}

function helperSetupSetupCardHtml(dash) {
  const paths = dash.paths;
  const health = dash.mod_health;
  const hs = helperSetupInfo(dash);
  const hasBarloFiles = !!(health && (health.mod_dir_present || (health.lovely_present && !health.lovely_external)));
  const isMac = paths.platform === "mac_os" || paths.platform === "macos";
  const installing = hs.phase === "installing";
  const ready = hs.phase === "ready";
  const failed = hs.phase === "error";
  const report = hs.report || S.installReport;
  const reportText = report ? `Installed v${esc(report.mod_version)}. Restart Balatro completely to load it.` : "";
  const reportWarnings = (report && report.warnings ? report.warnings : []).filter(
    (w) => !/Steam is running/i.test(w)
  );
  const warnings = reportWarnings.length
    ? `<div class="banner warn">${reportWarnings.map((w) => esc(w)).join("<br>")}</div>`
    : "";
  const statusBadge = installing
    ? `<span class="badge gold">Setting up…</span>`
    : ready
      ? `<span class="badge good">Ready</span>`
      : failed
        ? `<span class="badge bad">Needs attention</span>`
        : `<span class="badge warn">Not installed</span>`;
  const installLabel = installing
    ? "Setting up…"
    : ready
      ? "Repair / reinstall"
      : hs.phase === "suppressed" || hs.phase === "idle"
        ? "Set up Client Bridge Mod"
        : "Retry setup";
  const existingLovelyNote =
    health && health.lovely_external
      ? `<div class="small muted" style="margin-top:8px">Using existing Lovely install${health.steamodded_present ? " (Steamodded detected)" : ""}.</div>`
      : "";
  const errorBlock =
    failed || hs.phase === "suppressed"
      ? failed
        ? `<div class="banner bad" style="margin-top:12px">${esc(hs.message || "Couldn't set up the Client Bridge Mod.")}</div>`
        : `<div class="banner info" style="margin-top:12px">The Client Bridge Mod is uninstalled. Barlo Client needs it to read your game.</div>`
      : "";
  return `<div class="card">
    <div class="row spread">
      <h2 style="margin:0">Client Bridge Mod</h2>
      ${statusBadge}
    </div>
    <p class="sub small" style="margin-top:10px">${esc(CLIENT_BRIDGE_MOD_LINE)}</p>
    ${existingLovelyNote}
    ${errorBlock}
    ${report ? `<div class="banner info" style="margin-top:12px">${reportText}</div>` : ""}
    ${warnings}
    <div class="row" style="margin-top:12px">
      <button class="primary" data-action="installMod" ${installing || S.busy.install ? "disabled" : ""}>${S.busy.install ? "Installing…" : esc(installLabel)}</button>
      ${isMac && ready ? `<button class="secondary" data-action="launchGameLovely">Launch Balatro (Lovely)</button>` : ""}
      ${hasBarloFiles ? `<button class="danger" data-action="uninstallMod" ${S.busy.uninstall || installing ? "disabled" : ""}>Uninstall &amp; restore backups</button>` : ""}
    </div>
    <div class="small muted" style="margin-top:14px;line-height:1.7">
      <div>Client Bridge Mod: ${health && health.installed ? "v" + esc(health.mod_version || "?") + " installed" : "not installed"} · Lovely injector: v${esc((S.info && S.info.lovely_version) || "0.10.0")}</div>
      ${hs.error ? `<div class="mono" style="word-break:break-word">Last error: ${esc(hs.error)}</div>` : ""}
    </div>
    <label class="check-row tiny-check" style="margin-top:10px" title="Adds --disable-console to Balatro's Steam launch options (and the macOS Lovely launcher). Restart Steam if it was already open.">
      <input type="checkbox" ${S.hideLovelyConsole ? "checked" : ""} onchange="barlo.toggleHideLovelyConsole(this.checked)" />
      <span>Hide Lovely console on Balatro startup (adds --disable-console to Steam launch options)</span>
    </label>
    ${S.lovelyConsoleNotice ? `<div class="small" style="margin-top:6px;margin-left:21px;color:#d6c294;font-weight:600">${esc(S.lovelyConsoleNotice)}</div>` : ""}
    <label class="check-row tiny-check" style="margin-top:10px" title="When off, a run stops counting toward unlocks, stake stickers, achievements and stats as soon as you ask the AI. Enable to let AI-supported runs count normally.">
      <input type="checkbox" ${S.aiRunsCount ? "checked" : ""} onchange="barlo.toggleAiRunsCount(this.checked)" />
      <span>AI-supported runs count for unlockables, stake stickers, achievements, etc.</span>
    </label>
    <div class="small muted" style="margin-top:6px">${S.aiRunsCount ? "Warning: runs played with AI will count toward your profile, unlocks, stake stickers, achievements and stats." : "A run stops counting toward your profile, unlocks, stake stickers, achievements and stats as soon as you ask the AI."}</div>
  </div>`;
}

function setupView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  const paths = dash.paths;
  if (!paths) return onboardingHtml();
  const hs = helperSetupInfo(dash);
  const phaseBadge =
    hs.phase === "ready"
      ? `<span class="badge good">Ready</span>`
      : hs.phase === "installing"
        ? `<span class="badge gold">Setting up…</span>`
        : hs.phase === "error"
          ? `<span class="badge bad">Needs attention</span>`
          : `<span class="badge warn">Not installed</span>`;
  let html = `<div class="page-head"><div><h1>Setup</h1></div></div>`;
  html += `<div class="card">
    <div class="row spread">
      <h2 style="margin:0">Game &amp; folders</h2>
      ${phaseBadge}
    </div>
    <table class="kv-table">
      <tr><th>Game folder</th><td class="mono">${esc(paths.game_dir)}</td></tr>
      <tr><th>Save folder</th><td class="mono">${esc(paths.save_dir)}</td></tr>
      <tr><th>Mods folder</th><td class="mono">${esc(paths.mods_dir)}</td></tr>
      <tr><th>Platform</th><td>${esc(paths.platform)}${paths.via_proton ? " · Proton" : ""}</td></tr>
    </table>
    <div class="form-row" style="margin-top:12px">
      <button class="secondary" data-action="browseFolder">Change folder…</button>
      <button class="ghost" data-action="autoDetect">Auto-detect</button>
    </div>
    <div class="form-row">
      <input id="manual-path" type="text" placeholder="…or paste the Balatro folder path" style="flex:1;min-width:220px" value="${esc(S.manualPath)}" />
      <button class="secondary" data-action="setGamePath">Use this folder</button>
    </div>
    ${paths.via_proton ? `<div class="banner info">Steam Deck / Proton: if the mod does not load, try Steam launch option <span class="mono">WINEDLLOVERRIDES="winmm=n,b" %command%</span></div>` : ""}
  </div>`;
  html += helperSetupSetupCardHtml(dash);

  const info = S.info;
  const report = (dash && dash.helper_setup && dash.helper_setup.report) || S.installReport;
  const enc = report ? JSON.stringify(report, null, 2) : "";
  const au = (dash && dash.app_update) || {};
  const updateError = au.error ? `<div class="banner bad" style="margin-top:10px">${esc(au.error)}</div>` : "";
  const updateAvailable =
    au.available && !au.installed_version
      ? `<div class="banner info" style="margin-top:10px">New version v${esc(au.available.version)} is available${au.available.notes ? ": " + esc(String(au.available.notes).slice(0, 240)) : "."}</div>`
      : "";
  const updateInstalled = au.installed_version
    ? `<div class="banner info" style="margin-top:10px">Update v${esc(au.installed_version)} installed. Restart Barlo to use it.</div>`
    : "";
  const updateProgress =
    au.installing && (S.appUpdateProgress || au.progress)
      ? (() => {
          const p = S.appUpdateProgress || au.progress;
          const total = p.total ? Number(p.total) : 0;
          const done = p.downloaded ? Number(p.downloaded) : 0;
          const pct = total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0;
          return `<div class="progress" style="margin-top:10px"><div style="width:${pct}%"></div></div>
            <div class="small muted" style="margin-top:6px">${esc(fmtBytes(done))}${total ? " / " + esc(fmtBytes(total)) + ` (${pct}%)` : ""}</div>`;
        })()
      : "";
  const lastChecked = au.last_checked_ms ? ` · last checked ${esc(fmtTime(au.last_checked_ms))}` : "";
  html += `<div class="card">
    <h2>Updates</h2>
    <div class="small muted">Barlo Client v${esc((info && info.version) || au.current_version || "")}${lastChecked}</div>
    ${updateAvailable}${updateInstalled}${updateError}${updateProgress}
    <div class="row" style="margin-top:12px">
      <button class="secondary" data-action="checkAppUpdate" ${au.checking || au.installing || S.busy.updateCheck ? "disabled" : ""}>${au.checking || S.busy.updateCheck ? "Checking…" : "Check for updates"}</button>
      ${
        au.installed_version
          ? `<button class="primary" data-action="restartApp">Restart Barlo</button>`
          : au.available
            ? `<button class="primary" data-action="installAppUpdate" ${au.installing || S.busy.updateInstall ? "disabled" : ""}>${au.installing || S.busy.updateInstall ? "Downloading…" : "Download & install"}</button>`
            : ""
      }
    </div>
    <label class="check-row tiny-check" style="margin-top:10px" title="Checks GitHub Releases quietly when Barlo Client starts.">
      <input type="checkbox" ${au.auto_check !== false ? "checked" : ""} onchange="barlo.toggleAutoCheckUpdates(this.checked)" />
      <span>Check for updates on startup</span>
    </label>
  </div>
  <div class="card">
    <h2>Logs</h2>
    <button class="secondary" data-action="loadLogs" ${S.busy.logs ? "disabled" : ""}>${S.busy.logs ? "Reading…" : "Refresh logs"}</button>
    ${S.logs !== null ? `<pre class="logs">${esc(S.logs || "(empty log)")}</pre>` : ""}
  </div>
  <div class="card">
    <h2>Developer trace</h2>
    <p class="sub small" style="margin-top:0">Writes a JSONL trace of settled game states and recommendations for replay/model development.</p>
    <label class="check-row">
      <input type="checkbox" ${S.devTrace && S.devTrace.enabled ? "checked" : ""} onchange="barlo.toggleDevTrace(this.checked)" />
      <span>Enable developer trace</span>
    </label>
    ${S.devTrace && S.devTrace.path ? `<div class="mono small muted" style="margin-top:8px;word-break:break-all">${esc(S.devTrace.path)}</div>` : ""}
  </div>
  <div class="card">
    <h2>About</h2>
    ${info ? `
      <div class="small muted" style="line-height:1.7">
        <div><strong>Barlo Client</strong> v${esc(info.version)}</div>
        <div>Simulator target: Balatro ${esc(info.supported_game_version)}</div>
        <div>Bundled Client Bridge Mod hash: <span class="mono">${esc(info.bundled_mod_hash.slice(0, 24))}…</span></div>
        <div>Pinned Lovely: v${esc(info.lovely_version)} (MIT)</div>
        <div>Data folder: <span class="mono">${esc(info.data_dir)}</span></div>
        <div>Registry: <span class="mono">${esc(info.registry_url)}</span></div>
      </div>` : `<div class="muted small">Loading…</div>`}
  </div>`;
  if (enc) html += `<details style="margin-top:12px"><summary>Last install report</summary><pre class="logs">${esc(enc)}</pre></details>`;
  return html;
}
// <div class="card">
//   <h2>Remove Barlo data</h2>
//   <p class="sub small" style="margin-top:0">Uninstalls the Client Bridge Mod and Lovely changes (restoring backups) and removes downloaded models, settings, logs and caches. Saves and unrelated mods are never touched.</p>
//   <button class="danger" data-action="cleanupAll" ${S.busy.cleanup ? "disabled" : ""}>${S.busy.cleanup ? "Removing…" : "Remove all Barlo data & Client Bridge Mod"}</button>
// </div>

function stateRenderSig(st) {
  if (!st) return null;
  return {
    key: stateKey(st),
    decision_key: decisionKey(st),
    status: st.status,
    stale: st.stale,
    error: st.error || null,
    version_warning: st.version_warning || null,
    profile: st.profile || null,
    game_version: st.game_version || null,
    can_act: !!st.can_act,
    mod_version: st.mod_version || null,
    action_protocol: st.action_protocol || null,
    summary: st.summary || null,
  };
}

function updatePlayTransientUi() {
  if (S.playMode === "play") {
    const btn = document.querySelector(".play-btn");
    if (btn) {
      const manual = btn.dataset.action === "playMove";
      btn.disabled = !(S.state && S.state.can_act) || !!S.busy.play || (manual && isControlScreenState(S.state));
    }
    return;
  }
  const roundEval = isRoundEvalState(S.state);
  const controlScreen = isControlScreenState(S.state);
  const btn = document.querySelector(".ask-btn");
  if (btn) {
    btn.disabled = !!S.busy.ask || roundEval || controlScreen;
    btn.textContent = S.busy.ask ? "Thinking…" : controlScreen ? "No moves" : roundEval ? "Cash out in Balatro" : "Ask";
  }
  document.querySelectorAll(".rec-refresh").forEach((refresh) => {
    refresh.disabled = !!S.busy.ask;
  });
}

function renderIfChanged(force) {
  // Never replace the Play view while the delay slider is being dragged.
  if (S.autoDelayEditing && !force) return;
  syncNotices();
  renderSidebar();
  renderUpdates();
  const downloadsSig = JSON.stringify(S.downloads);
  const appUpdateSig = JSON.stringify(S.appUpdateProgress);
  const busyForView = S.tab === "play" ? null : S.busy;
  const sig = JSON.stringify([
    S.tab,
    S.dashboard,
    stateRenderSig(S.state),
    S.recommendation,
    S.recKey,
    S.recHandKey,
    S.recJokerKey,
    S.logs,
    downloadsSig,
    appUpdateSig,
    busyForView,
    S.installReport,
    S.modConfig,
    S.autoAsk,
    S.preview,
    S.playMode,
    S.autoplay,
    S.historyOpen,
    S.devTrace,
    S.hideLovelyConsole,
    S.lovelyConsoleNotice,
    S.aiRunsCount,
    S.autoSettingsOpen,
    S.showPerDeck,
    S.modelInfo,
    S.sidebarCollapsed,
    S.modelMenuOpen,
  ]);
  if (!force && sig === S.lastSig) {
    if (S.tab === "play") updatePlayTransientUi();
    return;
  }
  S.lastSig = sig;
  let html = "";
  if (S.tab === "play") html = playView();
  else if (S.tab === "models") html = modelsView();
  else if (S.tab === "setup") html = setupView();
  const view = document.getElementById("view");
  view.innerHTML = html;
  bindInputs();
  if (S.recFlash) S.recFlash = false;
}

function handleClick(event) {
  const toastClose = event.target.closest("[data-toast-close]");
  if (toastClose) {
    dismissToast(Number(toastClose.dataset.toastClose));
    return;
  }
  if (S.modelMenuOpen && !event.target.closest(".model-picker-wrap")) {
    S.modelMenuOpen = false;
    renderIfChanged(true);
  }
  if (S.autoSettingsOpen && !event.target.closest(".auto-settings-wrap")) {
    S.autoSettingsOpen = false;
    renderIfChanged(true);
  }
  const el = event.target.closest("[data-action]");
  if (!el) return;
  const action = el.dataset.action;
  if (action === "toggleHistory" && event.target.closest(".autoplay-history")) {
    return;
  }
  if (action && actions[action]) {
    event.preventDefault();
    actions[action](el);
  }
}

document.addEventListener("click", handleClick);

window.addEventListener("DOMContentLoaded", () => {
  loadInitial();
  setInterval(loadState, 500);
  setInterval(loadAutoplayStatus, 300);
  setInterval(loadDashboard, 2500);
  setInterval(() => {
    const dash = S.dashboard;
    const hs = dash && dash.helper_setup;
    const au = dash && dash.app_update;
    if (
      (hs && hs.phase === "installing") ||
      (au && (au.checking || au.installing)) ||
      S.busy.updateInstall
    ) {
      loadDashboard();
    }
  }, 500);
});
