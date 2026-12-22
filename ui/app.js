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
  askError: null,
  tab: "play",
  logs: null,
  downloads: {},
  busy: {},
  installReport: null,
  installError: null,
  manualPath: "",
  modConfig: { enabled: true, poll_ms: 200 },
  lastSig: "",
  toastTimer: null,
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
    game_over: "Game over",
  };
  return map[p] || p || "Unknown";
}

function showToast(msg, kind) {
  const el = document.getElementById("toast");
  el.textContent = msg;
  el.className = "toast " + (kind || "");
  clearTimeout(S.toastTimer);
  S.toastTimer = setTimeout(() => el.classList.add("hidden"), 4500);
}

// ---------------------------------------------------------------------------
// Data loading
// ---------------------------------------------------------------------------

async function loadInitial() {
  try {
    const [info, dashboard, state] = await Promise.all([
      invoke("get_app_info"),
      invoke("get_dashboard"),
      invoke("get_state"),
    ]);
    S.info = info;
    S.dashboard = dashboard;
    S.state = state;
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
    const prevKey = S.state ? stateKey(S.state) : null;
    const newKey = stateKey(state);
    S.state = state;
    if (newKey !== prevKey) {
      S.recommendation = null;
      S.recKey = null;
      S.askError = null;
    } else if (S.recommendation && S.recKey && S.recKey !== newKey) {
      S.recommendation = null;
      S.recKey = null;
    }
    renderIfChanged();
  } catch (e) {
    // Ignore polling errors; next poll retries.
  }
}

function installEventListeners() {
  if (tauri && tauri.event && tauri.event.listen) {
    tauri.event.listen("download-progress", (event) => {
      const p = event.payload;
      S.downloads[p.model_id] = { downloaded: p.downloaded, total: p.total };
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
    renderIfChanged(true);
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
      S.installError = null;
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
      S.installError = null;
      try {
        S.installReport = await invoke("install_companion_mod");
        showToast("Companion mod installed.", "good");
        S.dashboard = await invoke("get_dashboard");
      } catch (e) {
        const msg = String(e && e.message ? e.message : e);
        S.installError = msg;
        showToast("Install failed: " + msg, "bad");
      }
    });
  },
  async uninstallMod() {
    if (!window.confirm("Remove the companion mod and restore any backed-up files?")) return;
    await withBusy("uninstall", async () => {
      await invoke("uninstall_companion_mod");
      S.installReport = null;
      S.dashboard = await invoke("get_dashboard");
      showToast("Companion mod removed and backups restored.", "good");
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
    const revision = el.dataset.revision;
    if (!window.confirm(`Delete ${modelId} (${shortRev(revision)}) from this computer?`)) return;
    await withBusy("delete:" + modelId, async () => {
      await invoke("delete_model", { modelId, revision });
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
    S.busy.ask = true;
    S.askError = null;
    renderIfChanged();
    try {
      const res = await invoke("ask_barlo");
      if (res.ok && res.recommendation) {
        S.recommendation = res.recommendation;
        S.recKey = stateKey(S.state);
      } else {
        S.recommendation = null;
        S.askError = { kind: res.error_kind || "error", message: res.error || "Something went wrong." };
      }
    } catch (e) {
      S.askError = { kind: "error", message: String(e && e.message ? e.message : e) };
    } finally {
      S.busy.ask = false;
      renderIfChanged();
    }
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
  openCard(el) {
    const url = el.dataset.url;
    if (url) window.open(url, "_blank");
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
  if (card.perishable > 0) tags.push("perishable " + card.perishable);
  if (card.detail) tags.push(card.detail);
  return tags;
}

function playingCardHtml(card, index, opts) {
  const classes = ["playing-card"];
  if (card.kind === "hidden") classes.push("hidden");
  if (card.kind === "playing" && isRedSuit(card.suit)) classes.push("red");
  if (opts && opts.highlighted && opts.highlighted.has(index)) classes.push("highlight");
  if (opts && opts.forced && opts.forced.has(index)) classes.push("forced");
  if (card.debuff) classes.push("dim");
  const tags = cardSubTags(card);
  const sub = tags.length ? `<span class="sub-tag">${esc(tags[0])}</span>` : "";
  const label = card.kind === "hidden" ? "?" : card.label || card.center || "?";
  return `<div class="${classes.join(" ")}" title="${esc(card.center)}${tags.length ? " · " + esc(tags.join(", ")) : ""}">${esc(label)}${sub}</div>`;
}

function entityCardHtml(card, index, opts) {
  const classes = ["entity-card"];
  if (opts && opts.highlighted && opts.highlighted.has(index)) classes.push("highlight");
  const tags = cardSubTags(card);
  const sub = [card.edition, card.seal ? card.seal + " seal" : "", card.enhancement, tags.filter((t) => !["foil", "holo", "polychrome", "negative"].includes(t)).join(" ")].filter(Boolean).join(" · ");
  const cost = card.cost !== undefined && card.cost !== null && opts && opts.showCost ? ` · $${card.cost}` : "";
  return `<div class="${classes.join(" ")}" title="${esc(tags.join(", "))}">${esc(card.label || card.center || "card")}<span class="sub-tag">${esc(sub + cost)}</span></div>`;
}

function cardsArea(title, groupName, list, summary, highlighted, forced, opts) {
  if (!list || list.length === 0) return "";
  let html = `<div class="area"><div class="area-title">${esc(title)} <span class="badge">${list.length}</span></div><div class="cards">`;
  list.forEach((card, i) => {
    if (groupName === "hand") {
      html += playingCardHtml(card, i, { highlighted, forced });
    } else if (groupName === "pack" || groupName === "shop") {
      html += entityCardHtml(card, i, { highlighted, showCost: true });
    } else {
      html += entityCardHtml(card, i, { highlighted });
    }
  });
  html += "</div></div>";
  return html;
}

function actionPickArea(action) {
  if (!action) return "none";
  if (action.pick_area) return action.pick_area;
  if (action.action === "REORDER_JOKERS") return "jokers";
  return action.picks && action.picks.length ? "hand" : "none";
}

function stateSummaryHtml(summary, rec) {
  const pickArea = actionPickArea(rec && rec.action);
  const highlighted =
    pickArea !== "none" && rec && rec.action && rec.action.picks
      ? new Set(rec.action.picks.filter((p) => p >= 0))
      : new Set();
  const areaHighlighted = (area) => (area === pickArea ? highlighted : new Set());
  const forced = new Set(summary.forced || []);
  const cleared = summary.blind_chips > 0 ? Math.min(100, Math.round((summary.chips / summary.blind_chips) * 100)) : 0;
  let html = `
    <div class="card">
      <div class="row spread" style="margin-bottom:12px">
        <div>
          <h2 style="margin:0">${esc(phaseName(summary.phase))}</h2>
          <div class="muted small">Ante ${esc(summary.ante)} · Round ${esc(summary.round)} · ${esc(summary.blind || "Blind")}${summary.is_boss ? " (Boss)" : ""}</div>
        </div>
        <div class="row">
          ${summary.blind_disabled ? '<span class="badge good">Blind disabled</span>' : ""}
          <span class="badge">${esc(summary.deck_key.replace("b_", "").replaceAll("_", " "))}</span>
          <span class="badge gold">${esc(summary.stake_name || "Stake " + summary.stake)}</span>
        </div>
      </div>
      <div class="stat-grid">
        <div class="stat"><div class="k">Blind score</div><div class="v">${Math.round(summary.chips)} <span class="muted small">/ ${Math.round(summary.blind_chips)}</span></div><div class="meter"><div style="width:${cleared}%"></div></div></div>
        <div class="stat"><div class="k">Hands left</div><div class="v">${esc(summary.hands_left)}</div></div>
        <div class="stat"><div class="k">Discards left</div><div class="v">${esc(summary.discards_left)}</div></div>
        <div class="stat"><div class="k">Money</div><div class="v">$${esc(summary.dollars)}</div></div>
        <div class="stat"><div class="k">Jokers</div><div class="v">${summary.jokers.length} <span class="muted small">/ ${esc(summary.joker_slots)}</span></div></div>
        <div class="stat"><div class="k">Deck</div><div class="v small">${esc(summary.deck_size)} cards</div></div>
      </div>
      ${cardsArea("Your hand", "hand", summary.hand, summary, areaHighlighted("hand"), forced)}
      ${cardsArea("Jokers", "jokers", summary.jokers, summary, areaHighlighted("jokers"), forced)}
      ${cardsArea("Consumables", "consumables", summary.consumables, summary, areaHighlighted("consumables"), forced)}
      ${cardsArea("Shop", "shop", summary.shop, summary, areaHighlighted("shop"), forced)}
      ${cardsArea("Booster packs", "boosters", summary.boosters, summary, areaHighlighted("boosters"), forced)}
      ${cardsArea("Vouchers", "vouchers", summary.vouchers, summary, areaHighlighted("vouchers"), forced)}
      ${cardsArea("Pack cards", "pack", summary.pack, summary, areaHighlighted("pack"), forced)}
      ${summary.hand_levels && Object.keys(summary.hand_levels).length ? `
        <div class="area"><div class="area-title">Hand levels</div>
        <div class="row small muted">${Object.entries(summary.hand_levels).slice(0, 6).map(([name, lv]) => `<span class="badge">${esc(name)} lv ${esc(lv.level)} (${Math.round(lv.chips)}×${lv.mult})</span>`).join(" ")}</div></div>` : ""}
    </div>`;
  return html;
}

function recommendationHtml(rec, dashboard) {
  const model = dashboard.models.find((m) => m.id === rec.model_id);
  const modelName = rec.model_display_name || rec.model_id;
  const headline = model && model.headline ? model.headline : "";
  const conf = Math.min(100, Math.max(0, rec.confidence * 100));
  const confLabel = conf >= 1 ? conf.toFixed(1) + "%" : conf.toFixed(2) + "%";
  const typeLabels = { play: "Play a hand", discard: "Discard", shop: "Shop action", other: "Action" };
  const type = typeLabels[rec.action.action_type] || "Action";
  return `
    <div class="card recommendation">
      <div class="row spread">
        <h3 style="margin:0;color:#f1e2b4">What Barlo would do</h3>
        <span class="badge gold">${esc(configValue(type))}</span>
      </div>
      <div class="rec-label">${esc(rec.action.label)}</div>
      ${rec.action.picked && rec.action.picked.length ? `<div class="row" style="margin-bottom:10px">${rec.action.picked.map((p) => `<span class="badge">${esc(p)}</span>`).join("")}</div>` : ""}
      <div class="rec-meta">
        <span class="badge">Confidence ${esc(confLabel)}</span>
        <span class="badge">Critic value ${rec.value >= 0 ? "+" : ""}${Number(rec.value).toFixed(1)}</span>
        <span class="badge">${Number(rec.inference_ms).toFixed(0)} ms on this PC</span>
      </div>
      <div class="meter" title="Model confidence in this action"><div style="width:${conf}%"></div></div>
      <div class="disclaimer">
        <strong>${esc(modelName)}</strong>${headline ? ` — ${esc(headline)}` : ""}.<br />
        Confidence is how sure the model is about this action, not your chance of winning. Barlo is giving advice, not playing for you.
      </div>
    </div>`;
}

function configValue(v) {
  return v;
}

function askErrorHtml(err) {
  if (!err) return "";
  if (err.kind === "no_model") {
    return `<div class="banner warn">No model installed yet. <button class="secondary" data-action="goModels" style="margin-left:8px">Open Models</button></div>`;
  }
  if (err.kind === "no_state") {
    return `<div class="banner info">${esc(err.message)}</div>`;
  }
  if (err.kind === "no_game") {
    return `<div class="banner warn">${esc(err.message)}</div>`;
  }
  return `<div class="banner bad"><strong>Inference failed.</strong> ${esc(err.message)}</div>`;
}

// ---------------------------------------------------------------------------
// Views
// ---------------------------------------------------------------------------

function renderSidebar() {
  const nav = document.getElementById("nav");
  const tabs = [
    ["play", "♠", "Play"],
    ["models", "⬇", "Models"],
    ["setup", "🔧", "Setup"],
    ["settings", "⚙", "Settings"],
  ];
  nav.innerHTML = tabs
    .map(
      ([id, ico, label]) =>
        `<button data-action="tab" data-tab="${id}" class="${S.tab === id ? "active" : ""}"><span class="ico">${ico}</span>${label}</button>`
    )
    .join("");

  const dash = S.dashboard;
  const chipModel = document.getElementById("chip-model");
  if (dash && dash.selected_model) {
    const card = dash.models.find((m) => m.id === dash.selected_model);
    const name = card ? card.display_name : dash.selected_model;
    chipModel.textContent = "Model: " + name;
    chipModel.className = "chip good";
  } else {
    chipModel.textContent = "No model selected";
    chipModel.className = "chip warn";
  }
  const chipGame = document.getElementById("chip-game");
  if (S.state && S.state.status === "ready") {
    chipGame.textContent = "Game state: live";
    chipGame.className = "chip good";
  } else if (S.state && (S.state.status === "stale" || S.state.status === "locked")) {
    chipGame.textContent = "Game state: " + S.state.status;
    chipGame.className = "chip warn";
  } else if (dash && dash.paths && dash.mod_health && dash.mod_health.installed) {
    chipGame.textContent = "Waiting for game…";
    chipGame.className = "chip";
  } else if (dash && dash.paths) {
    chipGame.textContent = "Mod not installed";
    chipGame.className = "chip warn";
  } else {
    chipGame.textContent = "Balatro not found";
    chipGame.className = "chip";
  }
}

function renderUpdates() {
  const root = document.getElementById("update-root");
  const updates = (S.dashboard && S.dashboard.pending_updates) || [];
  if (!updates.length) {
    root.innerHTML = "";
    return;
  }
  root.innerHTML = updates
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
}

function onboardingHtml() {
  return `
    <div class="page-head"><div><h1>Welcome to Barlo</h1><p class="sub">A friendly Balatro advisor. Download a model, install the tiny read-only game helper with one click, and ask <strong>“What would Barlo do?”</strong> whenever you get stuck. Nothing asks for a terminal or admin rights.</p></div></div>
    <div class="panel-grid">
      <div class="card">
        <div class="welcome-emoji">♦️</div>
        <h2>Find your Balatro game</h2>
        <p class="sub small">We looked in the usual Steam and game folders but couldn't find Balatro automatically. Pick the folder that contains <strong>Balatro.exe</strong> (Windows/Linux) or <strong>Balatro.app</strong> (macOS).</p>
        <div class="row">
          <button class="primary" data-action="browseFolder">Browse for folder…</button>
          <button class="secondary" data-action="autoDetect">Try auto-detect again</button>
        </div>
        <div class="form-row" style="margin-top:14px">
          <input id="manual-path" type="text" placeholder="e.g. C:\\Program Files (x86)\\Steam\\steamapps\\common\\Balatro" style="flex:1;min-width:220px" value="${esc(S.manualPath)}" />
          <button class="secondary" data-action="setGamePath">Use this folder</button>
        </div>
        ${S.busy.paths ? '<div class="muted small">Checking folder…</div>' : ""}
      </div>
      <div class="card">
        <h2>What the companion mod does</h2>
        <div class="steps">
          <div class="step"><div class="step-num">1</div><div><strong>Reads only.</strong> At settled decision points it writes a JSON snapshot of the game state to your Balatro save folder. It never plays moves or edits saves.</div></div>
          <div class="step"><div class="step-num">2</div><div><strong>Lovely loader.</strong> Balatro mods load through Lovely, the community-standard injector (MIT). If Lovely is already installed (for example via Steamodded), the app reuses it untouched; otherwise it installs a pinned, checksum-verified copy.</div></div>
          <div class="step"><div class="step-num">3</div><div><strong>Local inference.</strong> The model runs on your CPU. Your game state never leaves this computer.</div></div>
        </div>
        <button class="secondary" data-action="tab" data-tab="models">I don't have Balatro — just browse models</button>
      </div>
    </div>`;
}

function installModCardHtml(dash) {
  const paths = dash.paths;
  const health = dash.mod_health;
  const needsReinstall = health && (health.mod_dir_present || health.lovely_present) && !health.installed;
  return `
    <div class="card">
      <div class="row spread">
        <div>
          <h2 style="margin-bottom:4px">Balatro found ✓</h2>
          <div class="mono muted">${esc(paths.game_dir)}</div>
        </div>
        <span class="badge good">Detected</span>
      </div>
      <p class="sub small" style="margin-top:12px">Install the tiny read-only companion mod with one click. It loads through Lovely (the standard Balatro mod loader) and writes only the current game state to your save folder. Nothing asks for admin rights; an existing Lovely install is reused untouched, and files Barlo adds are removed on uninstall.</p>
      ${health && health.issues && health.issues.length ? `<div class="banner warn">${health.issues.map(esc).join("<br>")}</div>` : ""}
      ${S.installError ? `<div class="banner bad">${esc(S.installError)}</div>` : ""}
      ${S.installReport ? `<div class="banner info">Companion mod installed (hash ${esc(S.installReport.mod_hash.slice(0, 16))}…). Start Balatro and begin a run.${S.installReport.warnings.length ? "<br>" + S.installReport.warnings.map(esc).join("<br>") : ""}</div>` : ""}
      <div class="row" style="margin-top:12px">
        <button class="primary" data-action="installMod" ${S.busy.install ? "disabled" : ""}>${S.busy.install ? "Installing…" : needsReinstall ? "Reinstall companion mod" : "Install companion mod"}</button>
        <button class="ghost" data-action="tab" data-tab="setup">Details</button>
      </div>
    </div>`;
}

function playView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  if (!dash.paths) return onboardingHtml();
  const health = dash.mod_health;
  if (!health || !health.installed) return installModCardHtml(dash);

  const state = S.state;
  const summary = state && state.summary;
  const rec = S.recommendation;
  const isMac = dash.paths && (dash.paths.platform === "mac_os" || dash.paths.platform === "macos");
  let html = `<div class="page-head">
      <div><h1>Play</h1><p class="sub">Read the table, then ask Barlo for one clear recommendation.</p></div>
      <div class="row">
        ${isMac ? `<button class="primary" data-action="launchGameLovely">Launch Balatro (Lovely)</button>` : ""}
        ${renderModelSelector(dash)}
      </div>
    </div>`;

  if (state && state.version_warning) {
    html += `<div class="banner warn"><strong>Version warning:</strong> ${esc(state.version_warning)}</div>`;
  }
  if (state && state.stale) {
    html += `<div class="banner warn">The game state hasn't updated in a while. Make sure Balatro is running and you're at a decision point (choosing cards, shop, blind select, or a pack).</div>`;
  }
  if (dash.watch_error && state && (state.status === "error" || state.status === "missing")) {
    html += `<div class="banner bad">${esc(dash.watch_error)}</div>`;
  }

  if (!summary) {
    const status = state ? state.status : "waiting";
    let title = "Waiting for Balatro…";
    let body = "Start a run and get to a decision point — choosing cards, the shop, blind select, or opening a pack.";
    if (status === "error") {
      title = "Waiting for a valid game state…";
      body = state.error
        ? "The state file is being rewritten or was unreadable: " + state.error
        : "The state file is unreadable; retrying.";
    } else if (status === "missing") {
      body = "No state file yet. Make sure the companion mod is installed, launch Balatro through Lovely, and start a run.";
    } else if (status === "no_game") {
      title = "Balatro not found";
      body = "Set your Balatro folder in Setup.";
    }
    html += `<div class="panel-grid">
      <div class="card">
        <h2>${esc(title)}</h2>
        <p class="sub small">${esc(body)}</p>
        <div class="row"><span class="badge">${esc(status)}</span>${state && state.profile ? `<span class="badge">Profile ${esc(state.profile)}</span>` : ""}</div>
        <button class="ghost" data-action="tab" data-tab="setup" style="margin-top:12px">Check mod health</button>
      </div>
      <div class="card">
        <h2>What would Barlo do?</h2>
        <p class="sub small">Once a decision point is detected, the big button appears here. Barlo reads the visible table (face-down cards stay hidden) and runs the selected model locally.</p>
        <span class="badge">Local inference</span> <span class="badge">No state leaves your PC</span>
      </div>
    </div>`;
    return html;
  }

  const recCurrent = rec && S.recKey === stateKey(state);
  html += `<div class="panel-grid">
    <div>
      ${stateSummaryHtml(summary, recCurrent ? rec : null)}
    </div>
    <div>
      <div class="card">
        <h2 style="margin-bottom:4px">Stuck? Ask Barlo.</h2>
        <p class="sub small">One recommendation for this exact position, in plain words.</p>
        <button class="primary big" data-action="ask" ${S.busy.ask ? "disabled" : ""}>${S.busy.ask ? "Thinking…" : "What would Barlo do?"}</button>
        ${askErrorHtml(S.askError)}
      </div>
      ${recCurrent ? recommendationHtml(rec, dash) : ""}
      ${!recCurrent && !S.askError ? `<div class="card" style="margin-top:14px"><h3>How it works</h3><p class="sub small" style="margin:0">Press the button above. Barlo turns the visible table into the model's input, runs the model once on this PC, and explains the move. Nothing is sent over the internet.</p></div>` : ""}
    </div>
  </div>`;
  return html;
}

function renderModelSelector(dash) {
  const options = [];
  for (const m of dash.models) {
    for (const r of m.installed_revisions || []) {
      options.push({ modelId: m.id, revision: r.revision, sha256: r.sha256 || "", display: m.display_name || r.revision });
    }
  }
  if (!options.length) {
    return `<span class="badge warn">No model installed</span><button class="secondary" data-action="goModels">Get a model</button>`;
  }
  const currentId = dash.selected_model;
  const currentRev = dash.selected_revision;
  return `<label class="small muted">Model
    <select id="model-select" onchange="barlo.selectFromSelect(this)">
      ${options
        .map((o) => {
          const selected = o.modelId === currentId && o.revision === currentRev;
          const sha = o.sha256 ? ` · ${esc(String(o.sha256).slice(0, 12))}…` : "";
          return `<option value="${esc(o.modelId)}||${esc(o.revision)}" ${selected ? "selected" : ""}>${esc(o.display)} (${esc(shortRev(o.revision))}${sha})</option>`;
        })
        .join("")}
    </select>
  </label>`;
}

actions.selectFromSelect = async function (el) {
  const [modelId, revision] = String(el.value).split("||");
  await withBusy("select", async () => {
    await invoke("select_model", { modelId, revision });
    S.dashboard = await invoke("get_dashboard");
    showToast("Model selected.", "good");
  });
};

function modelsView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  let html = `<div class="page-head">
    <div><h1>Models</h1><p class="sub">The model list is signature-verified and every download is checked against its SHA-256 for both weights and model.json, then stored by revision. Updating an active model switches to the verified revision and removes the superseded one; every installed revision stays listed below.</p></div>
    <div class="row">
      <button class="secondary" data-action="refreshRegistry" ${S.busy.registry ? "disabled" : ""}>${S.busy.registry ? "Refreshing…" : "Refresh list"}</button>
    </div>
  </div>`;
  if (dash.registry_offline) {
    html += `<div class="banner info">You're offline — showing the last saved model list.</div>`;
  }
  if (dash.registry_error) {
    html += `<div class="banner bad">Couldn't refresh the model list: ${esc(dash.registry_error)}${!dash.has_registry ? " Check your internet connection and press Refresh list." : ""}</div>`;
  }
  if (!dash.models.length) {
    html += `<div class="card"><h2>No models yet</h2><p class="sub small">The model list hasn't loaded. Press “Refresh list” when you're online.</p></div>`;
    return html;
  }
  for (const m of dash.models) {
    const revisions = m.installed_revisions || [];
    const hasInstalled = revisions.length > 0;
    const exactInstalled = revisions.some((r) => r.revision === m.revision);
    const anySelected = revisions.some((r) => r.selected);
    const newest = revisions.length ? revisions[0] : null;
    const dl = S.downloads[m.id];
    const busy = !!S.busy["dl:" + m.id];
    const pct = dl && dl.total > 0 ? Math.min(100, Math.round((dl.downloaded / dl.total) * 100)) : 0;
    const downloadSize = fmtBytes(m.safetensors_bytes ?? (newest ? newest.bytes : null));
    html += `<div class="card model-card">
      <div class="head">
        <div>
          <div class="name">${esc(m.display_name)}</div>
          ${m.headline ? `<div class="headline">${esc(m.headline)}</div>` : ""}
        </div>
        <div class="row">
          ${anySelected ? '<span class="badge good">Selected</span>' : ""}
          ${hasInstalled ? `<span class="badge good">Installed${revisions.length > 1 ? ` · ${revisions.length} revisions` : ""}</span>` : ""}
          ${!m.downloadable && !hasInstalled ? `<span class="badge warn">Unavailable</span>` : ""}
          ${hasInstalled && !exactInstalled && m.downloadable ? `<span class="badge gold">Update available</span>` : ""}
        </div>
      </div>
      ${m.description ? `<div class="desc">${esc(m.description)}</div>` : ""}
      <div class="row small muted">
        <span class="badge">${esc(m.id)}</span>
        ${m.revision ? `<span class="badge">latest rev ${esc(shortRev(m.revision))}</span>` : ""}
        ${m.role ? `<span class="badge">${esc(m.role)}</span>` : ""}
        ${m.safetensors_sha256 ? `<span class="badge">SHA-256 ${esc(String(m.safetensors_sha256).slice(0, 12))}…</span>` : ""}
      </div>
      ${m.unavailable_reason && !hasInstalled ? `<div class="banner warn" style="margin-top:10px">${esc(m.unavailable_reason)}</div>` : ""}
      ${hasInstalled ? `<div style="margin-top:10px">${revisions
        .map((r) => `<div class="row spread" style="padding:8px 0;border-top:1px solid var(--border, #2a2f3a);gap:10px">
          <div class="row small" style="flex-wrap:wrap">
            <span class="badge ${r.selected ? "good" : ""}">rev ${esc(shortRev(r.revision))}${r.revision === m.revision ? " · latest" : ""}</span>
            ${r.selected ? '<span class="badge good">Selected</span>' : ""}
            <span class="muted">${esc(fmtBytes(r.bytes))}</span>
            ${r.installed_at ? `<span class="muted">installed ${esc(fmtDate(r.installed_at))}</span>` : ""}
            <span class="badge mono" title="${esc(r.sha256)}">${esc(String(r.sha256 || "").slice(0, 12))}…</span>
          </div>
          <div class="row">
            ${!r.selected ? `<button class="secondary" data-action="selectModel" data-model="${esc(m.id)}" data-revision="${esc(r.revision)}">Use this revision</button>` : ""}
            <button class="danger" data-action="deleteModel" data-model="${esc(m.id)}" data-revision="${esc(r.revision)}">Delete</button>
          </div>
        </div>`).join("")}</div>` : ""}
      <div class="actions">
        ${hasInstalled && m.downloadable && !exactInstalled && !busy ? `<button class="primary" data-action="downloadModel" data-model="${esc(m.id)}">Download update (${esc(downloadSize)})</button>` : ""}
        ${!hasInstalled && m.downloadable && !busy ? `<button class="primary" data-action="downloadModel" data-model="${esc(m.id)}">Download (${esc(downloadSize)})</button>` : ""}
        ${busy ? `<button class="danger" data-action="cancelDownload" data-model="${esc(m.id)}">Cancel download</button><span class="muted small">${pct}%${dl && dl.total ? ` · ${fmtBytes(dl.downloaded)} / ${fmtBytes(dl.total)}` : "starting…"}</span>` : ""}
        ${m.hf_card_url ? `<button class="ghost" data-action="openCard" data-url="${esc(m.hf_card_url)}">Model card ↗</button>` : ""}
      </div>
      ${busy ? `<div class="progress"><div style="width:${pct}%"></div></div>` : ""}
    </div>`;
  }
  return html;
}

function setupView() {
  const dash = S.dashboard;
  if (!dash) return `<div class="card">Loading…</div>`;
  const paths = dash.paths;
  const health = dash.mod_health;
  let html = `<div class="page-head"><div><h1>Setup</h1><p class="sub">Everything Barlo installs is per-user, backed up first, and removable here.</p></div></div>`;
  if (!paths) {
    html += onboardingHtml();
    return html;
  }
  html += `<div class="card">
    <div class="row spread">
      <h2 style="margin:0">Game & folders</h2>
      <span class="badge ${health && health.installed ? "good" : "warn"}">${health && health.installed ? "Mod installed ✓" : "Mod not installed"}</span>
    </div>
    <div class="stat-grid" style="margin-top:12px">
      <div class="stat"><div class="k">Game folder</div><div class="v small mono">${esc(paths.game_dir)}</div></div>
      <div class="stat"><div class="k">Save folder</div><div class="v small mono">${esc(paths.save_dir)}</div></div>
      <div class="stat"><div class="k">Mods folder</div><div class="v small mono">${esc(paths.mods_dir)}</div></div>
      <div class="stat"><div class="k">Platform</div><div class="v small">${esc(paths.platform)}${paths.via_proton ? " · Proton" : ""}</div></div>
    </div>
    <div class="form-row" style="margin-top:14px">
      <button class="secondary" data-action="browseFolder">Change folder…</button>
      <button class="ghost" data-action="autoDetect">Auto-detect</button>
    </div>
    <div class="form-row">
      <input id="manual-path" type="text" placeholder="…or paste the Balatro folder path" style="flex:1;min-width:220px" value="${esc(S.manualPath)}" />
      <button class="secondary" data-action="setGamePath">Use this folder</button>
    </div>
    ${paths.via_proton ? `<div class="banner info">Steam Deck / Proton: Barlo configures the Wine <span class="mono">winmm</span> override in Balatro's Proton prefix automatically on install. If the mod does not load, set this Steam launch option: <span class="mono">WINEDLLOVERRIDES="winmm=n,b" %command%</span></div>` : ""}
  </div>`;

  html += `<div class="card">
    <h2>Companion mod</h2>
    <div class="row">
      <span class="badge ${health && health.mod_dir_present ? "good" : "bad"}">Mod files ${health && health.mod_dir_present ? "present" : "missing"}</span>
      <span class="badge ${health && health.lovely_present ? "good" : "bad"}">Lovely ${health && health.lovely_present ? "present" : "missing"}${health && health.lovely_present && health.lovely_external ? " (existing)" : ""}</span>
      ${health && health.steamodded_present ? `<span class="badge good">Steamodded detected</span>` : ""}
      <span class="badge ${health && health.hash_match ? "good" : "warn"}">Hash ${health && health.hash_match ? "match" : "not verified"}</span>
      ${health && health.mod_hash ? `<span class="badge mono" title="${esc(health.mod_hash)}">${esc(health.mod_hash.slice(0, 12))}…</span>` : ""}
    </div>
    <div class="sub small" style="margin-top:10px">${health && health.lovely_external
      ? `Using your existing Lovely install${health.steamodded_present ? " (Steamodded detected)" : ""}. Barlo will leave it untouched.`
      : `Lovely v${esc((S.info && S.info.lovely_version) || "0.10.0")} will be installed only if it is not already present.`}</div>
    ${health && health.issues && health.issues.length ? `<div class="banner warn" style="margin-top:10px">${health.issues.map(esc).join("<br>")}</div>` : ""}
    ${S.installError ? `<div class="banner bad">${esc(S.installError)}</div>` : ""}
    ${S.installReport ? `<div class="banner info">Installed v${esc(S.installReport.mod_version)} ${S.installReport.lovely_reused ? "and kept your existing Lovely install" : `with Lovely v${esc(S.installReport.lovely_version)}`}.${S.installReport.warnings.length ? "<br>" + S.installReport.warnings.map(esc).join("<br>") : ""}</div>` : ""}
    <p class="sub small" style="margin-top:12px">Lovely is an MIT-licensed Lua injector placed in the game folder (it is the standard Balatro mod loader). If Lovely is already present (for example via Steamodded), Barlo reuses it and never overwrites or removes it. When Barlo installs Lovely itself, uninstalling removes only those files and restores backups. Barlo refuses to overwrite a non-Lovely <span class="mono">winmm.dll</span>.</p>
    <div class="row">
      <button class="primary" data-action="installMod" ${S.busy.install ? "disabled" : ""}>${S.busy.install ? "Installing…" : health && health.installed ? "Reinstall mod" : "Install companion mod"}</button>
      ${(paths.platform === "mac_os" || paths.platform === "macos") && health && health.installed ? `<button class="secondary" data-action="launchGameLovely">Launch Balatro (Lovely)</button>` : ""}
      ${health && (health.mod_dir_present || health.lovely_present) ? `<button class="danger" data-action="uninstallMod" ${S.busy.uninstall ? "disabled" : ""}>Uninstall & restore backups</button>` : ""}
    </div>
  </div>`;
  return html;
}

function settingsView() {
  const info = S.info;
  const dash = S.dashboard;
  const enc = S.installReport ? JSON.stringify(S.installReport, null, 2) : "";
  let html = `<div class="page-head"><div><h1>Settings</h1><p class="sub">Small controls, logs, and details about what this app touches.</p></div></div>`;
  html += `<div class="panel-grid">
    <div>
      <div class="card">
        <h2>Companion mod behaviour</h2>
        <div class="form-row">
          <label class="radio"><input id="cfg-enabled" type="checkbox" ${S.modConfig.enabled ? "checked" : ""} /> Generate advice state file</label>
        </div>
        <div class="form-row">
          <label class="small muted">Poll interval (ms)</label>
          <input id="cfg-poll" type="number" min="50" max="60000" step="50" value="${esc(S.modConfig.poll_ms)}" style="width:110px" />
          <span class="muted small">The mod writes a snapshot at each settled decision point; this is its polling budget.</span>
        </div>
        <button class="secondary" data-action="saveModConfig" ${!dash || !dash.paths ? "disabled" : ""}>Save mod settings</button>
      </div>
      <div class="card">
        <h2>Model updates</h2>
        <p class="sub small" style="margin-bottom:10px">The app checks the public model registry and remembers the last revision you saw per model. When a new revision appears, a Download / Later banner shows up.</p>
        <button class="secondary" data-action="refreshRegistry" ${S.busy.registry ? "disabled" : ""}>Check model list now</button>
        ${dash && dash.registry_offline ? `<span class="badge warn" style="margin-left:8px">Offline — using cached list</span>` : ""}
      </div>
      <div class="card">
        <h2>Files Barlo touches</h2>
        ${dash && dash.managed_files && dash.managed_files.length
          ? `<div class="small" style="line-height:1.8">${dash.managed_files.map((f) => `<div class="row spread"><span class="mono small">${esc(f.path)}</span><span class="badge ${f.managed ? "warn" : "good"}">${f.managed ? "managed by Barlo" : "left untouched"}</span></div>`).join("")}</div>`
          : `<p class="sub small" style="margin:0">No game folder selected yet.</p>`}
      </div>
      <div class="card">
        <h2>Privacy</h2>
        <p class="sub small" style="margin:0">Local-only by design: no telemetry, no cloud inference, no game-state uploads. Network traffic is limited to fetching the model registry, verified model downloads, and the pinned Lovely release during mod installation.</p>
      </div>
    </div>
    <div>
      <div class="card">
        <h2>Logs</h2>
        <p class="sub small">A local log with rotation lives in your app data folder. Share it only if you choose to.</p>
        <button class="secondary" data-action="loadLogs" ${S.busy.logs ? "disabled" : ""}>${S.busy.logs ? "Reading…" : "Refresh logs"}</button>
        ${S.logs !== null ? `<pre class="logs">${esc(S.logs || "(empty log)")}</pre>` : ""}
      </div>
      <div class="card">
        <h2>About</h2>
        ${info ? `
          <div class="small muted" style="line-height:1.8">
            <div><strong>Barlo Client</strong> v${esc(info.version)}</div>
            <div>Simulator target: Balatro ${esc(info.supported_game_version)}</div>
            <div>Bundled companion mod hash: <span class="mono">${esc(info.bundled_mod_hash.slice(0, 24))}…</span></div>
            <div>Pinned Lovely: v${esc(info.lovely_version)} (MIT)</div>
            <div>Data folder: <span class="mono">${esc(info.data_dir)}</span></div>
            <div>Registry: <span class="mono">${esc(info.registry_url)}</span></div>
          </div>` : `<div class="muted small">Loading…</div>`}
        <div class="disclaimer">Barlo is not affiliated with or endorsed by Balatro's creators. Barlo gives advice, not guarantees; face-down cards stay hidden. Third-party notices are in THIRD_PARTY_NOTICES.md.</div>
      </div>
    </div>
  </div>`;
  if (enc) html += `<details style="margin-top:12px"><summary>Last install report</summary><pre class="logs">${esc(enc)}</pre></details>`;
  return html;
}

function renderIfChanged(force) {
  renderSidebar();
  renderUpdates();
  const downloadsSig = JSON.stringify(S.downloads);
  const sig = JSON.stringify([
    S.tab,
    S.dashboard,
    S.state,
    S.recommendation,
    S.recKey,
    S.askError,
    S.logs,
    downloadsSig,
    S.busy,
    S.installReport,
    S.installError,
    S.modConfig,
  ]);
  if (!force && sig === S.lastSig) return;
  S.lastSig = sig;
  let html = "";
  if (S.tab === "play") html = playView();
  else if (S.tab === "models") html = modelsView();
  else if (S.tab === "setup") html = setupView();
  else if (S.tab === "settings") html = settingsView();
  const view = document.getElementById("view");
  view.innerHTML = html;
  bindInputs();
}

function handleClick(event) {
  const el = event.target.closest("[data-action]");
  if (!el) return;
  const action = el.dataset.action;
  if (action && actions[action]) {
    event.preventDefault();
    actions[action](el);
  }
}

document.addEventListener("click", handleClick);

window.addEventListener("DOMContentLoaded", () => {
  loadInitial();
  setInterval(loadState, 500);
  setInterval(loadDashboard, 2500);
});
