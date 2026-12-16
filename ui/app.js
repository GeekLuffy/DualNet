const invoke = window.__TAURI__?.core?.invoke;
const tauriWin = window.__TAURI__?.window?.getCurrentWindow?.();
function escHtml(v) {
  return String(v ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}
const DARK_COLORS = ["#10b981", "#e2e8f0", "#f59e0b", "#38bdf8", "#f43f5e"];
const LIGHT_COLORS = ["#059669", "#2563eb", "#d97706", "#0284c7", "#e11d48"];
function cssVar(name) { return getComputedStyle(document.documentElement).getPropertyValue(name).trim(); }
function getColors() { return document.documentElement.getAttribute("data-theme") === "light" ? LIGHT_COLORS : DARK_COLORS; }

let usageHistory = { cap_period: "daily", adapters: {} };
let nicAliases = {};
try { nicAliases = JSON.parse(localStorage.getItem("dualnet.aliases") || "{}") || {}; } catch {}
function displayNicName(raw) {
  return (raw && nicAliases[raw]) ? nicAliases[raw] : (raw || "");
}
function startNicRename(spanEl, rawName) {
  if (!spanEl || spanEl.querySelector("input")) return;
  const cur = displayNicName(rawName);
  const inp = document.createElement("input");
  inp.type = "text";
  inp.value = cur;
  inp.maxLength = 24;
  inp.className = "dl-in";
  inp.style.cssText = "width:120px;padding:1px 6px;font-size:12px;font-family:var(--sans);font-weight:700;";
  const commit = (save) => {
    if (save) {
      const val = inp.value.trim();
      if (val && val !== rawName) nicAliases[rawName] = val;
      else delete nicAliases[rawName];
      try { localStorage.setItem("dualnet.aliases", JSON.stringify(nicAliases)); } catch {}
    }
    renderNics(lastIfaces);
    drawPipeline();
    drawChart(lastIfaces);
  };
  inp.onkeydown = (e) => {
    if (e.key === "Enter") { e.preventDefault(); commit(true); }
    else if (e.key === "Escape") { e.preventDefault(); commit(false); }
  };
  inp.onblur = () => commit(true);
  spanEl.textContent = "";
  spanEl.appendChild(inp);
  inp.focus();
  inp.select();
}

const sysDarkMq = window.matchMedia ? window.matchMedia("(prefers-color-scheme: dark)") : null;
let theme = localStorage.getItem("dualnet.theme") || "dark";
let accentDark = localStorage.getItem("dualnet.accentDark") || "#10b981";
let accentLight = localStorage.getItem("dualnet.accentLight") || "#059669";
let density = localStorage.getItem("dualnet.density") === "compact" ? "compact" : "default";
let textSize = localStorage.getItem("dualnet.textSize") || "md";
let fontStyle = localStorage.getItem("dualnet.fontStyle") || "sys";
let cornerRadius = localStorage.getItem("dualnet.cornerRadius") || "round";
let reducedMotion = localStorage.getItem("dualnet.reducedMotion") === "1";

function resolvedTheme() {
  if (theme === "system") return (sysDarkMq && !sysDarkMq.matches) ? "light" : "dark";
  return theme === "light" ? "light" : "dark";
}
function applyAccent() {
  const eff = resolvedTheme();
  const hex = eff === "light" ? accentLight : accentDark;
  document.documentElement.style.setProperty("--emerald", hex);
  DARK_COLORS[0] = accentDark;
  LIGHT_COLORS[0] = accentLight;
  document.querySelectorAll(".swatch").forEach(el => {
    el.classList.toggle("active", el.getAttribute("data-accent") === accentDark);
  });
}
function applyTheme() {
  const eff = resolvedTheme();
  if (eff === "light") document.documentElement.setAttribute("data-theme", "light");
  else document.documentElement.removeAttribute("data-theme");
  ["system", "light", "dark"].forEach(k => {
    document.getElementById("th-" + k)?.classList.toggle("active", theme === k);
  });
  applyAccent();
}
function applyDensity() {
  if (density === "compact") document.documentElement.setAttribute("data-density", "compact");
  else document.documentElement.removeAttribute("data-density");
  document.getElementById("den-default")?.classList.toggle("active", density === "default");
  document.getElementById("den-compact")?.classList.toggle("active", density === "compact");
}
function applyVisualPrefs() {
  const sizes = { sm: "11px", md: "13px", lg: "15.5px" };
  const fonts = {
    sys: '"Segoe UI", -apple-system, Inter, sans-serif',
    clean: 'Inter, "Segoe UI Variable", "Segoe UI", sans-serif',
    mono: '"Cascadia Code", "JetBrains Mono", Consolas, monospace',
  };
  const radii = { sharp: "4px", round: "10px", soft: "15px" };
  const sz = sizes[textSize] || "13px";
  document.documentElement.style.fontSize = sz;
  document.documentElement.style.setProperty("--ui-font-size", sz);
  document.documentElement.style.setProperty("--sans", fonts[fontStyle] || fonts.sys);
  document.documentElement.style.setProperty("--radius", radii[cornerRadius] || "10px");
  if (reducedMotion) document.documentElement.setAttribute("data-motion", "reduced");
  else document.documentElement.removeAttribute("data-motion");
  ["sm", "md", "lg"].forEach(k => document.getElementById("fs-" + k)?.classList.toggle("active", textSize === k));
  ["sys", "clean", "mono"].forEach(k => document.getElementById("ff-" + k)?.classList.toggle("active", fontStyle === k));
  ["sharp", "round", "soft"].forEach(k => document.getElementById("rad-" + k)?.classList.toggle("active", cornerRadius === k));
  const mb = document.getElementById("motionBtn");
  if (mb) {
    mb.textContent = reducedMotion ? "REDUCED" : "SMOOTH";
    mb.style.borderColor = reducedMotion ? "var(--amber)" : "var(--line)";
    mb.style.color = reducedMotion ? "var(--amber)" : "var(--text)";
  }
}
function setTextSize(s) {
  textSize = s;
  try { localStorage.setItem("dualnet.textSize", s); } catch {}
  applyVisualPrefs();
}
function setFontStyle(f) {
  fontStyle = f;
  try { localStorage.setItem("dualnet.fontStyle", f); } catch {}
  applyVisualPrefs();
}
function setCornerRadius(r) {
  cornerRadius = r;
  try { localStorage.setItem("dualnet.cornerRadius", r); } catch {}
  applyVisualPrefs();
}
function toggleMotion() {
  reducedMotion = !reducedMotion;
  try { localStorage.setItem("dualnet.reducedMotion", reducedMotion ? "1" : "0"); } catch {}
  applyVisualPrefs();
}
function setThemeMode(m) {
  theme = m;
  try { localStorage.setItem("dualnet.theme", m); } catch {}
  applyTheme();
  drawPipeline();
  drawChart(lastIfaces);
  drawSparklines();
}
function setAccent(darkHex, lightHex) {
  accentDark = darkHex;
  accentLight = lightHex || darkHex;
  try {
    localStorage.setItem("dualnet.accentDark", accentDark);
    localStorage.setItem("dualnet.accentLight", accentLight);
  } catch {}
  applyAccent();
  renderNics(lastIfaces);
  drawPipeline();
  drawChart(lastIfaces);
  drawSparklines();
}
function setDensity(d) {
  density = d === "compact" ? "compact" : "default";
  try { localStorage.setItem("dualnet.density", density); } catch {}
  applyDensity();
}
if (sysDarkMq) {
  sysDarkMq.addEventListener("change", () => {
    if (theme === "system") { applyTheme(); drawPipeline(); drawChart(lastIfaces); drawSparklines(); }
  });
}
applyTheme();
applyDensity();
applyVisualPrefs();

let detected = [];
let selectedState = {};
let running = false;
let autoWeight = false;
let autoConnect = false;
let hideIp = false;
let routeMode = "proxy"; // "proxy" | "sys" | "tun"
let strategy = "combine";
let rules = [];
let mode = "rx";
let rxHist = {}, txHist = {};
let peakRx = 0, peakTx = 0;
let lastIfaces = [];
let configLoaded = false;
let updateTimer = null;
let hoverIdx = -1;
let animPhase = 0;

function winMin() { tauriWin?.minimize(); }
function winMax() { tauriWin?.toggleMaximize(); }
function winHide() { tauriWin?.close(); }

function fmtBytes(b) {
  b = b || 0;
  if (b < 1024 * 1024) return (b / 1024).toFixed(0) + " KB";
  if (b < 1024 ** 3) return (b / (1024 ** 2)).toFixed(1) + " MB";
  return (b / (1024 ** 3)).toFixed(2) + " GB";
}
function fmtUp(s) {
  s = Math.max(0, Math.floor(s || 0));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  return h > 0 ? `${h}h ${m}m ${sec}s` : (m > 0 ? `${m}m ${sec}s` : `${sec}s`);
}
function copyText(txt, el) {
  navigator.clipboard?.writeText(txt).then(() => {
    if (!el) return;
    const old = el.innerHTML;
    el.textContent = "COPIED";
    setTimeout(() => { el.innerHTML = old; }, 800);
  }).catch(() => {});
}
function copyEndpoint(el) {
  const p = document.getElementById("portInput").value || 1080;
  copyText(`127.0.0.1:${p}`, el);
}
function syncPorts() {
  const inp = document.getElementById("portInput");
  let p = parseInt(inp.value, 10);
  if (isNaN(p) || p < 1024) p = 1024;
  if (p > 65535) p = 65535;
  inp.value = p;
  const setInp = document.getElementById("setPortInput");
  if (setInp) setInp.value = p;
  document.getElementById("chipPort").textContent = p;
  document.querySelectorAll(".p-port").forEach(e => e.textContent = p);
  document.getElementById("c-aria").textContent = `aria2c -x 16 -s 16 --all-proxy=http://127.0.0.1:${p} <URL>`;
  document.getElementById("c-yt").textContent = `yt-dlp --proxy socks5://127.0.0.1:${p} <URL>`;
  if (configLoaded && !running) pushUpdate();
}
function setPage(p) {
  ["overview", "downloads", "rules", "logs", "settings"].forEach(id => {
    document.getElementById("page-" + id)?.classList.toggle("active", id === p);
    document.getElementById("nav-" + id)?.classList.toggle("active", id === p);
  });
  if (p === "overview") {
    requestAnimationFrame(() => { drawPipeline(); drawChart(lastIfaces); ensurePipeAnim(); });
  }
}

function maskIp(ip) {
  if (!hideIp || !ip) return ip || "";
  if (ip.includes(":")) return "••••:••••:••••";
  const parts = ip.split(".");
  return parts.length === 4 ? `${parts[0]}.${parts[1]}.•••.•••` : "•••.•••.•••";
}

function togglePipeline() {
  const sec = document.getElementById("pipeSection");
  const btn = document.getElementById("pipeToggleBtn");
  if (!sec || !btn) return;
  const collapsed = sec.classList.toggle("collapsed");
  btn.textContent = collapsed ? "SHOW" : "HIDE";
  try { localStorage.setItem("dualnet.pipeCollapsed", collapsed ? "1" : "0"); } catch {}
  requestAnimationFrame(() => { if (!collapsed) { drawPipeline(); ensurePipeAnim(); } drawChart(lastIfaces); });
}
if (localStorage.getItem("dualnet.pipeCollapsed") === "1") {
  document.getElementById("pipeSection")?.classList.add("collapsed");
  const b = document.getElementById("pipeToggleBtn");
  if (b) b.textContent = "SHOW";
}

function toggleHideIp() {
  hideIp = !hideIp;
  const b = document.getElementById("hideIpBtn");
  if (b) {
    b.textContent = hideIp ? "ON" : "OFF";
    b.style.borderColor = hideIp ? "var(--emerald)" : "var(--line)";
    b.style.color = hideIp ? "var(--emerald)" : "var(--muted)";
  }
  renderNics(lastIfaces);
}

let bootEnabled = false;
function renderAutoConnBtn() {
  const b = document.getElementById("autoConnBtn");
  if (!b) return;
  b.textContent = autoConnect ? "ON" : "OFF";
  b.style.borderColor = autoConnect ? "var(--emerald)" : "var(--line)";
  b.style.color = autoConnect ? "var(--emerald)" : "var(--muted)";
}
function toggleAutoConn() {
  autoConnect = !autoConnect;
  renderAutoConnBtn();
  pushUpdate();
}
async function clearLog() {
  if (invoke) await invoke("clear_events");
  document.getElementById("dEv").innerHTML = `<div class="ev"><span class="ev-t">--:--:--</span><span class="ev-i">Log cleared.</span></div>`;
}
async function resetActiveConns() {
  if (!invoke) return;
  await invoke("reset_connections");
  showToast("Active connections reset — apps reconnecting across enabled links.", true);
  poll();
}
async function openDlFolder() {
  if (!invoke) return;
  const dir = (document.getElementById("dlDir")?.value || "").trim() || null;
  try {
    await invoke("open_downloads_folder", { saveDir: dir });
  } catch (e) {
    showToast("Open folder failed: " + e);
  }
}
function syncDlDirLabel() {
  const val = (document.getElementById("dlDir")?.value || "").trim();
  const sub = document.getElementById("setDlSub");
  if (sub) sub.textContent = val || "Default: ~/Downloads/DualNet";
}
async function pickDlFolder() {
  if (!invoke) return;
  try {
    const picked = await invoke("pick_downloads_folder");
    if (picked) {
      document.getElementById("dlDir").value = picked;
      syncDlDirLabel();
      pushUpdate();
    }
  } catch (e) {
    showToast("Folder picker failed: " + e);
  }
}
function renderBootBtn() {
  const b = document.getElementById("bootBtn");
  if (!b) return;
  b.textContent = bootEnabled ? "ON" : "OFF";
  b.style.borderColor = bootEnabled ? "var(--emerald)" : "var(--line)";
  b.style.color = bootEnabled ? "var(--emerald)" : "var(--muted)";
}
async function toggleBoot() {
  if (!invoke) return;
  try {
    bootEnabled = await invoke("set_auto_start_status", { enabled: !bootEnabled });
    renderBootBtn();
  } catch (e) {
    showToast("Auto-start error: " + e);
  }
}

let dlStreams = 8;
function setDlStreams(n) {
  dlStreams = n;
  [4, 8, 16].forEach(k => document.getElementById("dlS" + k)?.classList.toggle("active", k === n));
}

function fmtEta(remBytes, speedMbps) {
  if (!speedMbps || speedMbps <= 0.05 || remBytes <= 0) return "";
  const secs = Math.round(remBytes / (speedMbps * 125000));
  if (secs < 60) return `${secs}s left`;
  const m = Math.floor(secs / 60), s = secs % 60;
  return m >= 60 ? `${Math.floor(m / 60)}h ${m % 60}m left` : `${m}m ${s}s left`;
}

async function startTurboDownload() {
  if (!invoke) return;
  const urlEl = document.getElementById("dlUrl");
  const url = (urlEl.value || "").trim();
  if (/^https?:\/\/(www\.|m\.|music\.)?(youtube\.com|youtu\.be)\//i.test(url)) {
    const p = document.getElementById("portInput")?.value || 1080;
    showToast(`YouTube URLs need yt-dlp — see Logs & Presets: yt-dlp --proxy socks5://127.0.0.1:${p} <URL>`);
    return;
  }
  const saveDir = (document.getElementById("dlDir")?.value || "").trim() || null;
  const chosen = detected
    .filter(d => selectedState[d.name]?.enabled)
    .map(d => [d.name, d.ip, selectedState[d.name]?.weight || 1]);
  try {
    await invoke("start_download", { url, saveDir, interfaces: chosen, streams: dlStreams });
    urlEl.value = "";
    pollDownloads();
  } catch (e) {
    showToast("Download error: " + e);
  }
}

async function cancelDl(id) {
  if (!invoke) return;
  await invoke("cancel_download", { id });
  pollDownloads();
}
async function pauseDl(id) {
  if (!invoke) return;
  try {
    await invoke("pause_download", { id });
    pollDownloads();
  } catch (e) {
    showToast("Pause error: " + e);
  }
}
async function resumeDl(id) {
  if (!invoke) return;
  const chosen = detected
    .filter(d => selectedState[d.name]?.enabled)
    .map(d => [d.name, d.ip, selectedState[d.name]?.weight || 1]);
  try {
    await invoke("resume_download", { id, interfaces: chosen });
    pollDownloads();
  } catch (e) {
    showToast("Resume error: " + e);
  }
}
async function removeDl(id) {
  if (!invoke) return;
  await invoke("remove_download", { id });
  pollDownloads();
}
async function clearFinishedDl() {
  if (!invoke) return;
  await invoke("clear_finished_downloads");
  pollDownloads();
}
async function retryDl(id) {
  if (!invoke) return;
  const saveDir = (document.getElementById("dlDir")?.value || "").trim() || null;
  const chosen = detected
    .filter(d => selectedState[d.name]?.enabled)
    .map(d => [d.name, d.ip, selectedState[d.name]?.weight || 1]);
  try {
    await invoke("retry_download", { id, saveDir, interfaces: chosen });
    pollDownloads();
  } catch (e) {
    showToast("Retry error: " + e);
  }
}

let clipWatch = localStorage.getItem("dualnet.clipWatch") === "1";
let lastClipUrl = "";
function renderClipWatchBtn() {
  const b = document.getElementById("clipWatchBtn");
  if (b) {
    b.textContent = clipWatch ? "CLIP WATCH: ON" : "CLIP WATCH: OFF";
    b.style.borderColor = clipWatch ? "var(--emerald)" : "var(--line)";
    b.style.color = clipWatch ? "var(--emerald)" : "var(--muted)";
  }
  const sb = document.getElementById("setClipBtn");
  if (sb) {
    sb.textContent = clipWatch ? "ON" : "OFF";
    sb.style.borderColor = clipWatch ? "var(--emerald)" : "var(--line)";
    sb.style.color = clipWatch ? "var(--emerald)" : "var(--muted)";
  }
}
function resetUiDefaults() {
  try {
    localStorage.removeItem("dualnet.hideGuide");
    localStorage.removeItem("dualnet.pipeCollapsed");
    localStorage.removeItem("dualnet.clipWatch");
    localStorage.removeItem("dualnet.theme");
    localStorage.removeItem("dualnet.accentDark");
    localStorage.removeItem("dualnet.accentLight");
    localStorage.removeItem("dualnet.density");
    localStorage.removeItem("dualnet.textSize");
    localStorage.removeItem("dualnet.fontStyle");
    localStorage.removeItem("dualnet.cornerRadius");
    localStorage.removeItem("dualnet.reducedMotion");
    localStorage.removeItem("dualnet.aliases");
    localStorage.removeItem("dualnet.toured");
  } catch {}
  theme = "dark"; accentDark = "#10b981"; accentLight = "#059669"; density = "default";
  textSize = "md"; fontStyle = "sys"; cornerRadius = "round"; reducedMotion = false; nicAliases = {};
  applyTheme(); applyDensity(); applyVisualPrefs();
  clipWatch = false; renderClipWatchBtn();
  document.getElementById("pipeSection")?.classList.remove("collapsed");
  const pb = document.getElementById("pipeToggleBtn");
  if (pb) pb.textContent = "HIDE";
  const g = document.getElementById("guideBanner");
  if (g) g.style.display = "flex";
  showToast("UI preferences restored to defaults.", true);
}
function toggleClipWatch() {
  clipWatch = !clipWatch;
  try { localStorage.setItem("dualnet.clipWatch", clipWatch ? "1" : "0"); } catch {}
  renderClipWatchBtn();
}
renderClipWatchBtn();

const DOWNLOAD_EXT_RE = /^https?:\/\/\S+\.(zip|iso|exe|msi|7z|tar\.gz|dmg|rar|bin)(\?\S*)?$/i;
window.addEventListener("focus", async () => {
  if (!clipWatch || !navigator.clipboard?.readText) return;
  try {
    const txt = (await navigator.clipboard.readText()).trim();
    if (txt && txt !== lastClipUrl && DOWNLOAD_EXT_RE.test(txt)) {
      lastClipUrl = txt;
      document.getElementById("dlUrl").value = txt;
      setPage("downloads");
      showToast("Grabbed download URL from clipboard.", true);
    }
  } catch {}
});

const dlBox = document.getElementById("dDl");
if (dlBox) {
  dlBox.addEventListener("dragover", (e) => { e.preventDefault(); dlBox.style.outline = "1px dashed var(--emerald)"; });
  dlBox.addEventListener("dragleave", () => { dlBox.style.outline = "none"; });
  dlBox.addEventListener("drop", (e) => {
    e.preventDefault();
    dlBox.style.outline = "none";
    const raw = (e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain") || "").trim();
    const url = raw.split(/\r?\n/).find(l => /^https?:\/\//i.test(l.trim()));
    if (url) {
      document.getElementById("dlUrl").value = url.trim();
      setPage("downloads");
    }
  });
}

async function pollDownloads() {
  if (!invoke) return;
  try {
    const list = await invoke("get_downloads");
    const activeCount = list.filter(d => d.status === "downloading" || d.status === "probing" || d.status === "paused").length;
    const badge = document.getElementById("dlNavBadge");
    if (badge) {
      badge.style.display = activeCount > 0 ? "inline-block" : "none";
      badge.textContent = activeCount;
    }
    const box = document.getElementById("dlList");
    if (!box) return;
    const sumEl = document.getElementById("dlSummary");
    if (sumEl) {
      if (list.length === 0) {
        sumEl.style.display = "none";
      } else {
        const activeN = list.filter(x => x.status === "downloading" || x.status === "probing").length;
        const doneN = list.filter(x => x.status === "done").length;
        const totMbps = list.filter(x => x.status === "downloading").reduce((a, x) => a + x.speed_mbps, 0);
        sumEl.style.display = "flex";
        sumEl.innerHTML = `<span>ACTIVE: <strong style="color:var(--text)">${activeN}</strong> &nbsp;·&nbsp; COMBINED: <strong style="color:var(--emerald)">${totMbps.toFixed(1)} Mbps</strong> &nbsp;·&nbsp; DONE: <strong style="color:var(--text)">${doneN}</strong></span><span>STREAMS: <strong style="color:var(--text)">${dlStreams}×</strong></span>`;
      }
    }
    if (list.length === 0) {
      const p = document.getElementById("portInput")?.value || 1080;
      box.innerHTML = `<div class="dl-empty" style="min-height:120px;padding:20px;">
        <div style="font-size:13px;font-weight:700;color:var(--text);">Drop or paste a direct file URL to accelerate across all enabled uplinks</div>
        <div>Splits HTTP ranges across ${dlStreams} parallel connections with Pause &amp; Resume.</div>
        <div class="chip-row" style="justify-content:center;margin-top:6px;">
          <button class="chip-btn" onclick="document.getElementById('dlUrl').value='https://speed.cloudflare.com/__down?bytes=52428800'">Test 50MB Multi-WAN</button>
          <button class="chip-btn" onclick="setPage('logs')">yt-dlp Proxy Preset</button>
        </div>
      </div>`;
      return;
    }
    const colors = getColors();
    box.innerHTML = list.map(d => {
      const pct = d.total_bytes > 0 ? Math.min(100, (d.downloaded_bytes / d.total_bytes) * 100) : (d.status === "done" ? 100 : 0);
      const totSegBytes = d.segments.reduce((a, s) => a + s.bytes, 0);
      const segs = d.segments.map((s, si) => {
        const share = totSegBytes > 0 ? ` · ${((s.bytes / totSegBytes) * 100).toFixed(0)}%` : "";
        return `<span class="dl-seg-pill" style="border-left:2px solid ${colors[si % colors.length]};">${escHtml(s.label)}: <strong style="color:var(--text)">${s.mbps.toFixed(1)}M</strong>${share}</span>`;
      }).join("");
      const eta = (d.status === "downloading" && d.total_bytes > d.downloaded_bytes) ? fmtEta(d.total_bytes - d.downloaded_bytes, d.speed_mbps) : "";
      let progHtml = "";
      if (d.status === "downloading" && totSegBytes > 0 && d.segments.length > 1) {
        progHtml = d.segments.map((s, si) => {
          const w = (pct * (s.bytes / totSegBytes)).toFixed(2);
          return `<div style="width:${w}%;background:${colors[si % colors.length]};"></div>`;
        }).join("");
      } else {
        const barCol = d.status === "paused" ? "var(--amber)" : (d.status === "error" ? "var(--rose)" : "var(--emerald)");
        progHtml = `<div style="width:${pct.toFixed(1)}%;background:${barCol};"></div>`;
      }
      let actions = "";
      if (d.status === "downloading" || d.status === "probing") {
        actions = `<strong style="color:var(--emerald)">${d.speed_mbps.toFixed(1)} Mbps</strong>${eta ? ` <span style="color:var(--muted);">(${eta})</span>` : ""}`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:8px;" onclick="pauseDl(${d.id})">Pause</button>`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:4px;" onclick="cancelDl(${d.id})">Cancel</button>`;
      } else if (d.status === "paused") {
        actions = `<span style="color:var(--amber);font-weight:700;">PAUSED</span>`
          + `<button class="btn-go" style="padding:2px 9px;font-size:10px;margin-left:8px;" onclick="resumeDl(${d.id})">Resume</button>`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:4px;" onclick="cancelDl(${d.id})">Cancel</button>`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:4px;" onclick="removeDl(${d.id})">Remove</button>`;
      } else {
        const col = d.status === "done" ? "var(--emerald)" : (d.status === "error" ? "var(--rose)" : "var(--amber)");
        actions = `<span style="color:${col};font-weight:700;">${escHtml(d.status.toUpperCase())}${d.error ? ": " + escHtml(d.error) : ""}</span>`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:8px;" onclick="retryDl(${Number(d.id)})">Retry</button>`
          + `<button class="btn-flat" style="padding:2px 8px;font-size:10px;margin-left:4px;" onclick="removeDl(${Number(d.id)})">Remove</button>`;
      }
      return `<div class="dl-card">
        <div style="display:flex;justify-content:space-between;align-items:center;gap:8px;flex-wrap:wrap;">
          <span style="color:var(--text);font-weight:700;font-size:12px;">${escHtml(d.filename)}</span>
          <span style="color:var(--muted);">${fmtBytes(d.downloaded_bytes)} / ${d.total_bytes > 0 ? fmtBytes(d.total_bytes) : "?"} (${pct.toFixed(0)}%) &nbsp; ${actions}</span>
        </div>
        <div class="dl-prog">${progHtml}</div>
        <div class="dl-segs">${segs}</div>
      </div>`;
    }).join("");
  } catch (e) {}
}
function setMode(m) {
  mode = m;
  document.getElementById("mRx").classList.toggle("active", m === "rx");
  document.getElementById("mTx").classList.toggle("active", m === "tx");
  const pk = document.getElementById("peakReadout");
  if (pk) pk.textContent = `PEAK: ${(mode === "tx" ? peakTx : peakRx).toFixed(1)}M`;
  drawChart(lastIfaces);
}

async function exportCsv() {
  if (!invoke) return;
  const csv = await invoke("export_csv");
  const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url; a.download = "dualnet_telemetry.csv"; a.click();
  URL.revokeObjectURL(url);
}

async function loadInterfaces() {
  if (!invoke) return;
  if (!configLoaded) {
    try {
      const cfg = await invoke("get_config");
      if (cfg.port) { document.getElementById("portInput").value = cfg.port; syncPorts(); }
      if (cfg.dns_servers && document.getElementById("setDnsInput")) { document.getElementById("setDnsInput").value = cfg.dns_servers; }
      autoWeight = !!cfg.auto_weight;
      autoConnect = !!cfg.auto_connect;
      strategy = cfg.strategy || "combine";
      rules = Array.isArray(cfg.rules) ? cfg.rules : [];
      if (cfg.download_dir) {
        document.getElementById("dlDir").value = cfg.download_dir;
        syncDlDirLabel();
      }
      routeMode = cfg.tun_mode ? "tun" : (cfg.sys_proxy ? "sys" : "proxy");
      renderRouteMode();
      renderStrategy();
      renderRules();
      renderAutoBtn();
      renderAutoConnBtn();
      if (cfg.interfaces) {
        for (const [k, s] of Object.entries(cfg.interfaces)) {
          selectedState[k] = { enabled: !!s.enabled, weight: s.weight || 1, max_gb: s.max_gb || 0 };
        }
      }
      configLoaded = true;
    } catch (e) {}
  }

  detected = await invoke("get_interfaces");
  await refreshUsageHistory();
  document.getElementById("nicCount").textContent = detected.length;
  for (const d of detected) {
    if (!selectedState[d.name]) {
      selectedState[d.name] = { enabled: d.recommended, weight: 1, max_gb: 0 };
    }
  }
  renderNics();
  const sel = document.getElementById("ruleTarget");
  if (sel) {
    sel.innerHTML = detected.length > 0
      ? detected.map(d => `<option value="${escHtml(d.name)}">${escHtml(d.name)}</option>`).join("")
      : `<option value="">No uplinks yet</option>`;
  }
}

function nicBadge(live, st) {
  if (!running || !st.enabled) return { t: st.enabled ? "READY" : "OFF", bg: "var(--surface-2)", fg: "var(--muted)" };
  if (live.cap_reached) return { t: "CAP HIT", bg: "rgba(245,158,11,0.16)", fg: "var(--amber)" };
  if (live.failover) return { t: "FAILOVER", bg: "rgba(245,158,11,0.16)", fg: "var(--amber)" };
  if (!live.online) return { t: "OFFLINE", bg: "rgba(239,68,68,0.14)", fg: "var(--rose)" };
  if (live.cooldown_sec > 0) return { t: `COOL ${live.cooldown_sec}s`, bg: "rgba(245,158,11,0.16)", fg: "var(--amber)" };
  return { t: "ONLINE", bg: "rgba(16,185,129,0.14)", fg: "var(--emerald)" };
}

let expandedTune = {};
function toggleNicTune(name) {
  expandedTune[name] = !expandedTune[name];
  renderNics(lastIfaces);
}

function renderNics(liveStats = []) {
  const map = {};
  for (const s of liveStats) map[s.name] = s;
  const list = document.getElementById("nicList");
  if (!list) return;
  if (detected.length === 0) {
    list.innerHTML = `<div class="dl-empty" style="min-height:140px;padding:18px;">
      <div style="font-weight:700;color:var(--text);">No Uplinks Detected</div>
      <div>Plug in Wi-Fi, Ethernet, or 5G USB tethering, or click <strong>REFRESH</strong> above.</div>
    </div>`;
    return;
  }
  list.innerHTML = "";

  detected.forEach((d, idx) => {
    const st = selectedState[d.name] || { enabled: false, weight: 1, max_gb: 0 };
    const uHist = usageHistory.adapters?.[d.name] || { daily_bytes: 0, monthly_bytes: 0, total_bytes: 0 };
    const priorUsed = usageHistory.cap_period === "monthly" ? (uHist.monthly_bytes || 0) : (uHist.daily_bytes || 0);
    const cfgCapBytes = st.max_gb > 0 ? Math.round(st.max_gb * 1024 * 1024 * 1024) : 0;
    const live = map[d.name] || { rx_mbps: 0, tx_mbps: 0, active_conns: 0, rx_bytes: 0, tx_bytes: 0, cap_bytes: cfgCapBytes, cap_used_bytes: priorUsed, cap_reached: cfgCapBytes > 0 && priorUsed >= cfgCapBytes, cooldown_sec: 0, online: true, ip: d.ip };
    const capUsed = live.cap_used_bytes ?? (live.rx_bytes + live.tx_bytes);
    const capTot = live.cap_bytes > 0 ? live.cap_bytes : cfgCapBytes;
    const capPct = capTot > 0 ? Math.min(100, (capUsed / capTot) * 100) : 0;
    const capCol = capPct >= 100 ? "var(--rose)" : (capPct >= 80 ? "var(--amber)" : "var(--emerald)");
    const capTip = `Today: ${fmtBytes(uHist.daily_bytes || 0)} • Month: ${fmtBytes(uHist.monthly_bytes || 0)}`;
    const b = nicBadge(live, st);

    const colors = getColors();
    const dotCol = colors[idx % colors.length];
    const rttTxt = live.latency_ms ? `${live.latency_ms}ms` : "";
    const el = document.createElement("div");
    el.className = "nic " + (st.enabled ? "active " : "") + (d.is_virtual ? "virtual " : "") + (expandedTune[d.name] ? "tune-open" : "");
    el.innerHTML = `
      <div class="nic-top">
        <div>
          <div class="nic-name">
            <span style="width:7px;height:7px;border-radius:50%;background:${st.enabled ? dotCol : "var(--muted)"};display:inline-block;"></span>
            <span data-nic="${escHtml(d.name)}" ondblclick="startNicRename(this, this.dataset.nic)" title="Double-click to rename (${escHtml(d.name)})" style="cursor:text;">${escHtml(displayNicName(d.name))}</span>
            <span class="badge" style="background:${d.is_virtual ? "rgba(245,158,11,0.14)" : "var(--surface-2)"};color:${d.is_virtual ? "var(--amber)" : "var(--muted)"}" title="${d.is_virtual ? "Virtual / VPN adapter" : "Physical network adapter"}">${d.is_virtual ? "VIRTUAL" : "HARDWARE"}</span>
            <span class="badge" id="b-${idx}" style="background:${b.bg};color:${b.fg}">${escHtml(b.t)}</span>
            <span class="badge" id="rtt-${idx}" style="display:${rttTxt ? "inline-block" : "none"};background:var(--surface-2);color:var(--muted);">${escHtml(rttTxt)}</span>
          </div>
          <div class="nic-ip" id="ip-${idx}">${escHtml(maskIp(live.ip || d.ip))}</div>
        </div>
        <label class="sw">
          <input type="checkbox" data-nic="${escHtml(d.name)}" ${st.enabled ? "checked" : ""} onchange="toggleNic(this.dataset.nic, this.checked)">
          <span class="sw-track"></span>
        </label>
      </div>
      <div class="nic-stats">
        <div><div class="ns-k">DOWN</div><div class="ns-v" id="rx-${idx}">${live.rx_mbps.toFixed(1)} M</div></div>
        <div><div class="ns-k">UP</div><div class="ns-v" id="tx-${idx}">${live.tx_mbps.toFixed(1)} M</div></div>
        <div><div class="ns-k">CONN / RX</div><div class="ns-v" id="cd-${idx}" title="${escHtml(capTip)}">${capTot > 0 ? `${fmtBytes(capUsed)} / ${fmtBytes(capTot)}` : `${live.active_conns} / ${fmtBytes(live.rx_bytes)}`}</div></div>
      </div>
      <canvas id="sp-${idx}" class="nic-spark"></canvas>
      <div class="cap-bar ${capTot > 0 ? "show" : ""}" id="cb-${idx}" title="${escHtml(capTip)}"><div class="cap-fill" id="cf-${idx}" style="width:${capPct.toFixed(1)}%;background:${capCol};"></div></div>
      <div class="nic-foot">
        <span>Share <strong id="wv-${idx}" style="color:var(--text)">${st.weight}x</strong> · Cap ${st.max_gb > 0 ? st.max_gb + "G" : "∞"}</span>
        <div style="display:flex;gap:5px;">
          <button class="chip-btn" data-ip="${escHtml(d.ip)}" onclick="probe(this.dataset.ip, ${idx})" title="Measure latency & public IP">Test</button>
          <button class="chip-btn" data-nic="${escHtml(d.name)}" onclick="toggleNicTune(this.dataset.nic)">${expandedTune[d.name] ? "Done ▴" : "Tune ▾"}</button>
        </div>
      </div>
      <div class="nic-tune">
        <div class="nic-ctrl">
          <span title="Traffic share: higher number sends more connections through this link">Share:</span>
          <input class="w-range" id="wr-${idx}" type="range" min="1" max="5" value="${st.weight}" ${autoWeight ? "disabled" : ""} data-nic="${escHtml(d.name)}" oninput="setW(this.dataset.nic, ${idx}, this.value)">
          <span title="Data cap in GB (0 = unlimited)">Cap GB:</span>
          <input class="cap-in" type="number" min="0" step="0.5" value="${st.max_gb || 0}" title="Data cap in GB (0 = unlimited)" data-nic="${escHtml(d.name)}" onchange="setC(this.dataset.nic, this.value)">
        </div>
        <div class="probe-out" id="pr-${idx}"></div>
      </div>
    `;
    list.appendChild(el);
  });
  const enabledCount = detected.filter(d => selectedState[d.name]?.enabled).length;
  const hint = document.getElementById("singleLinkHint");
  if (hint) hint.style.display = enabledCount === 1 ? "block" : "none";
  renderSplitBar();
}

function dismissGuide() {
  const g = document.getElementById("guideBanner");
  if (g) g.style.display = "none";
  try { localStorage.setItem("dualnet.hideGuide", "1"); } catch {}
}
function showGuide() {
  const g = document.getElementById("guideBanner");
  if (g) g.style.display = "flex";
  try { localStorage.removeItem("dualnet.hideGuide"); } catch {}
  setPage("overview");
}
if (localStorage.getItem("dualnet.hideGuide") === "1") {
  const g = document.getElementById("guideBanner");
  if (g) g.style.display = "none";
}

function toggleNic(name, checked) {
  if (selectedState[name]) selectedState[name].enabled = checked;
  renderNics(lastIfaces);
  pushUpdate();
}
function setW(name, idx, v) {
  if (selectedState[name]) selectedState[name].weight = parseInt(v, 10);
  const e = document.getElementById("wv-" + idx);
  if (e) e.textContent = v + "x";
  renderSplitBar();
  pushUpdate();
}
function renderCapPeriod() {
  const p = usageHistory?.cap_period === "monthly" ? "monthly" : "daily";
  const dBtn = document.getElementById("capPeriodDaily");
  const mBtn = document.getElementById("capPeriodMonthly");
  if (dBtn) dBtn.classList.toggle("active", p === "daily");
  if (mBtn) mBtn.classList.toggle("active", p === "monthly");
}

async function refreshUsageHistory() {
  if (!invoke) return;
  try {
    usageHistory = await invoke("get_usage_history");
    renderCapPeriod();
  } catch (e) {}
}

async function setCapPeriod(period) {
  if (!invoke) return;
  try {
    usageHistory = await invoke("set_cap_period", { period });
    renderCapPeriod();
    renderNics(lastIfaces);
    showToast(`Data-cap period set to ${period === "monthly" ? "Monthly" : "Daily"}`);
  } catch (e) {}
}

async function resetCapUsage() {
  if (!invoke) return;
  try {
    usageHistory = await invoke("reset_usage_history", { name: null });
    renderNics(lastIfaces);
    showToast("Persisted daily & monthly cap usage reset to 0");
  } catch (e) {}
}

function setC(name, v) {
  if (selectedState[name]) selectedState[name].max_gb = Math.max(0, parseFloat(v) || 0);
  pushUpdate();
}

function showToast(msg, isOk = false) {
  const bar = document.getElementById("toastBar");
  bar.style.background = isOk ? "rgba(16, 185, 129, 0.14)" : "rgba(239, 68, 68, 0.14)";
  bar.style.borderColor = isOk ? "rgba(16, 185, 129, 0.4)" : "rgba(239, 68, 68, 0.35)";
  bar.style.color = isOk ? "var(--emerald)" : "var(--rose)";
  document.getElementById("toastMsg").textContent = msg;
  bar.classList.add("show");
}
function hideToast() { document.getElementById("toastBar").classList.remove("show"); }

function setRouteMode(m) {
  if (running) return;
  routeMode = m;
  renderRouteMode();
}

function renderRouteMode() {
  document.getElementById("mProxy")?.classList.toggle("active", routeMode === "proxy");
  document.getElementById("mSys")?.classList.toggle("active", routeMode === "sys");
  document.getElementById("mTun")?.classList.toggle("active", routeMode === "tun");
  const isTun = routeMode === "tun";
  const chip = document.getElementById("endpointChip");
  const pin = document.getElementById("portInput");
  if (chip) chip.style.display = isTun ? "none" : "";
  if (pin) pin.style.display = isTun ? "none" : "";
}

function renderAutoBtn() {
  const b = document.getElementById("autoBtn");
  if (!b) return;
  b.textContent = autoWeight ? "AUTO: ON" : "AUTO: OFF";
  b.style.borderColor = autoWeight ? "var(--emerald)" : "var(--line)";
  b.style.color = autoWeight ? "var(--emerald)" : "var(--muted)";
  document.querySelectorAll(".w-range").forEach(r => { r.disabled = autoWeight; });
}

function toggleAutoWeight() {
  autoWeight = !autoWeight;
  renderAutoBtn();
  pushUpdate();
}

function setStrategy(s) {
  strategy = s;
  renderStrategy();
  pushUpdate();
}
function renderStrategy() {
  document.getElementById("sCombine")?.classList.toggle("active", strategy === "combine");
  document.getElementById("sSticky")?.classList.toggle("active", strategy === "sticky");
  document.getElementById("sPing")?.classList.toggle("active", strategy === "lowest_ping");
  document.getElementById("sBackup")?.classList.toggle("active", strategy === "backup");
}

function setDnsPreset(val) {
  const el = document.getElementById("setDnsInput");
  if (!el || el.disabled) { showToast("Stop TUN engine before changing DNS presets."); return; }
  el.value = val;
  pushUpdate();
  showToast("TUN DNS set to " + val, "ok");
}

function extractRulePattern(rawHost) {
  const s = (rawHost || "").replace(/^udp:/i, "").trim();
  const sep = s.indexOf(" · ");
  if (sep > 0) return s.slice(0, sep).trim();
  if (s.startsWith("[")) {
    const end = s.indexOf("]");
    return end > 1 ? s.slice(1, end) : s;
  }
  const colon = s.lastIndexOf(":");
  return colon > 0 ? s.slice(0, colon) : s;
}

function quickRule(pattern, action, ifaceName) {
  if (!pattern) return;
  if (rules.some(r => r.pattern.toLowerCase() === pattern.toLowerCase() && r.action === action)) {
    showToast(`Rule already exists for ${pattern}`);
    return;
  }
  rules.push({ pattern, action, target_iface: action === "pin" ? (ifaceName || null) : null });
  renderRules();
  pushUpdate();
  showToast(action === "pin" ? `Pinned ${pattern} to ${ifaceName}` : `Blocked ${pattern}`, "ok");
}

function addRule() {
  const pat = (document.getElementById("rulePat")?.value || "").trim();
  if (!pat) { showToast("Enter a domain or IP pattern first."); return; }
  const action = document.getElementById("ruleAct")?.value || "pin";
  const target_iface = action === "pin" ? (document.getElementById("ruleTarget")?.value || null) : null;
  rules.push({ pattern: pat, action, target_iface });
  document.getElementById("rulePat").value = "";
  renderRules();
  pushUpdate();
}
function removeRule(idx) {
  rules.splice(idx, 1);
  renderRules();
  pushUpdate();
}
function renderRules() {
  const box = document.getElementById("rulesList");
  if (!box) return;
  if (rules.length === 0) {
    box.innerHTML = `<div class="dl-empty" style="min-height:105px;padding:14px;">
      <div style="font-weight:700;color:var(--text);">No Routing Rules Yet</div>
      <div>Add an app (<code style="font-family:var(--mono);">chrome.exe</code>) or domain (<code style="font-family:var(--mono);">*.bank.com</code>) above to pin or block.</div>
    </div>`;
    return;
  }
  box.innerHTML = rules.map((r, idx) => {
    const desc = r.action === "pin" ? `PIN → ${r.target_iface || "Primary"}` : (r.action === "primary" ? "PRIMARY ONLY" : "BLOCK");
    return `<div style="display:flex;justify-content:space-between;align-items:center;padding:7px 9px;background:var(--bg);border:1px solid var(--line);border-radius:4px;font-family:var(--mono);font-size:11px;">
      <span><strong style="color:var(--text);">${escHtml(r.pattern)}</strong> <span style="color:var(--emerald);margin-left:8px;">${escHtml(desc)}</span></span>
      <button class="btn-flat" style="padding:2px 7px;font-size:10px;" onclick="removeRule(${idx})">Remove</button>
    </div>`;
  }).join("");
}

function pushUpdate() {
  clearTimeout(updateTimer);
  updateTimer = setTimeout(async () => {
    if (!invoke) return;
    const ifaces = detected.map(d => ({
      ip: d.ip, ipv6: d.ipv6 || null, name: d.name, label: d.name,
      enabled: !!selectedState[d.name]?.enabled,
      weight: selectedState[d.name]?.weight || 1,
      max_gb: selectedState[d.name]?.max_gb || 0,
    }));
    const port = parseInt(document.getElementById("portInput").value, 10) || 1080;
    const downloadDir = (document.getElementById("dlDir")?.value || "").trim() || null;
    const dnsServers = (document.getElementById("setDnsInput")?.value || "").trim() || null;
    await invoke("update_config", { interfaces: ifaces, port, autoWeight, autoConnect, downloadDir, strategy, rules, dnsServers, configState: selectedState });
  }, 200);
}

async function probe(ip, idx) {
  const el = document.getElementById("pr-" + idx);
  el.style.color = "var(--muted)";
  el.textContent = "Probing 3x TCP RTT + public IP...";
  try {
    const res = await invoke("test_interface", { ip });
    if (res.ok) {
      el.style.color = "var(--emerald)";
      el.textContent = `${res.latency_ms} ms • jitter ${res.jitter_ms} ms • ${maskIp(res.public_ip || "N/A")}`;
    } else {
      el.style.color = "var(--rose)";
      el.textContent = res.error || "Probe failed";
    }
  } catch (e) {
    el.style.color = "var(--rose)";
    el.textContent = "Probe error";
  }
}

function pingAll() {
  detected.forEach((d, idx) => {
    if (selectedState[d.name]?.enabled) probe(d.ip, idx);
  });
}

let lastSpeedSummary = "";
function applySpeedPill(totalMbps, summary) {
  lastSpeedSummary = summary;
  const pill = document.getElementById("speedPill");
  if (pill && totalMbps != null) {
    pill.style.display = "inline-block";
    pill.textContent = `LAST: ${Number(totalMbps).toFixed(1)} Mbps`;
    pill.title = summary + " (click to view)";
  }
}
function showLastSpeedTest() {
  if (lastSpeedSummary) showToast(lastSpeedSummary, true);
}
try {
  const savedSpd = JSON.parse(localStorage.getItem("dualnet.lastSpeedTest") || "null");
  if (savedSpd?.summary) applySpeedPill(savedSpd.total_mbps, savedSpd.summary);
} catch {}

async function runSpeedTest() {
  if (!invoke) return;
  const chosen = detected
    .filter(d => selectedState[d.name]?.enabled)
    .map(d => [d.name, d.ip]);
  if (chosen.length === 0) {
    showToast("Enable at least one network uplink to run a speed test.");
    return;
  }
  const btn = document.getElementById("speedTestBtn");
  btn.disabled = true;
  btn.textContent = "TESTING 5s...";
  try {
    const res = await invoke("run_speed_test", { interfaces: chosen });
    const parts = res.links.map(l => `${l.label}: ${l.ok ? l.mbps.toFixed(1) + " Mbps" : (l.error || "ERR")}`);
    const summary = `COMBINED ${res.total_mbps.toFixed(1)} Mbps (${res.duration_sec}s) — ` + parts.join(" • ");
    applySpeedPill(res.total_mbps, summary);
    try { localStorage.setItem("dualnet.lastSpeedTest", JSON.stringify({ total_mbps: res.total_mbps, summary })); } catch {}
    showToast(summary, true);
  } catch (e) {
    showToast("Speed test failed: " + e);
  } finally {
    btn.disabled = false;
    btn.textContent = "SPEED TEST (5s)";
  }
}

async function toggleProxy() {
  if (!invoke) return;
  hideToast();
  const btn = document.getElementById("toggleBtn");
  if (running) {
    if (btn) { btn.disabled = true; btn.textContent = "Stopping..."; }
    try {
      await invoke("stop_proxy");
      await refreshUsageHistory();
    } finally {
      if (btn) btn.disabled = false;
      poll();
    }
    return;
  }
  const chosen = detected.filter(d => selectedState[d.name]?.enabled).map(d => ({
    ip: d.ip, ipv6: d.ipv6 || null, name: d.name, label: d.name, enabled: true,
    weight: selectedState[d.name].weight, max_gb: selectedState[d.name].max_gb || 0,
  }));
  if (chosen.length === 0) {
    showToast("Enable at least one network uplink first.");
    return;
  }

  const port = parseInt(document.getElementById("portInput").value, 10) || 1080;
  syncPorts();
  if (btn) { btn.disabled = true; btn.textContent = "Starting..."; }
  try {
    const dnsServers = (document.getElementById("setDnsInput")?.value || "").trim() || null;
    await invoke("start_proxy", {
      interfaces: chosen,
      port,
      autoWeight,
      tunMode: routeMode === "tun",
      sysProxy: routeMode === "sys",
      strategy,
      rules,
      dnsServers,
      configState: selectedState,
    });
    rxHist = {}; txHist = {}; peakRx = 0; peakTx = 0;
  } catch (err) {
    showToast("Start failed: " + err);
  } finally {
    if (btn) btn.disabled = false;
  }
  poll();
}

async function poll() {
  if (!invoke) return;
  try {
    const st = await invoke("get_status");
    running = st.running;
    const led = document.getElementById("led");
    const stTxt = document.getElementById("stateText");
    const btn = document.getElementById("toggleBtn");
    const portIn = document.getElementById("portInput");
    const setPortIn = document.getElementById("setPortInput");
    if (portIn) {
      portIn.disabled = !!st.running;
      portIn.title = st.running ? "Stop engine to change port" : "Local SOCKS5/HTTP proxy port (1024-65535)";
    }
    if (setPortIn) setPortIn.disabled = !!st.running;
    const setDnsIn = document.getElementById("setDnsInput");
    const setDnsSub = document.getElementById("setDnsSub");
    if (setDnsIn) {
      const tunBusy = !!(st.running && st.tun_mode);
      setDnsIn.disabled = tunBusy;
      setDnsIn.title = tunBusy ? "Stop TUN engine to apply new DNS servers" : "Primary/secondary IPv4 DNS for ALL APPS (TUN)";
      if (setDnsSub) setDnsSub.textContent = tunBusy ? "Stop TUN to edit (applies on next TUN start)" : "Primary/secondary IPv4 DNS for ALL APPS (TUN)";
    }
    const tag = document.querySelector(".state-tag");
    if (st.running) {
      led.classList.add("on");
      if (tag) { tag.style.borderColor = "rgba(16,185,129,0.35)"; tag.style.color = "var(--emerald)"; }
      stTxt.textContent = st.tun_mode ? "TUN ACTIVE" : (st.sys_proxy ? `SYS :${st.port}` : `ACTIVE :${st.port}`);
      btn.textContent = "Stop Engine"; btn.className = "btn-halt";
      ensurePipeAnim();
    } else {
      led.classList.remove("on");
      if (tag) { tag.style.borderColor = "var(--line)"; tag.style.color = "var(--text)"; }
      stTxt.textContent = "STANDBY";
      btn.textContent = "Start Engine"; btn.className = "btn-go";
      drawPipeline();
    }

    document.getElementById("kMbs").textContent = st.total_rx_mbs.toFixed(2) + " MB/s";
    document.getElementById("kMbps").textContent = st.total_rx_mbps.toFixed(2) + " Mbps";
    document.getElementById("kTx").textContent = st.total_tx_mbps.toFixed(2) + " Mbps";
    document.getElementById("kConns").textContent = st.total_active_conns;
    document.getElementById("kUp").textContent = "Uptime " + fmtUp(st.uptime_sec);
    if (st.total_rx_mbps > peakRx) peakRx = st.total_rx_mbps;
    if (st.total_tx_mbps > peakTx) peakTx = st.total_tx_mbps;
    const pk = document.getElementById("peakReadout");
    if (pk) pk.textContent = `PEAK: ${(mode === "tx" ? peakTx : peakRx).toFixed(1)}M`;

    lastIfaces = st.interfaces || [];
    let totRx = 0, totF = 0;
    const map = {};
    for (const i of lastIfaces) {
      totRx += i.rx_bytes; totF += i.failures; map[i.name] = i;
      if (!rxHist[i.name]) rxHist[i.name] = new Array(60).fill(0);
      if (!txHist[i.name]) txHist[i.name] = new Array(60).fill(0);
      rxHist[i.name].push(i.rx_mbps); txHist[i.name].push(i.tx_mbps);
      if (rxHist[i.name].length > 60) rxHist[i.name].shift();
      if (txHist[i.name].length > 60) txHist[i.name].shift();
    }
    document.getElementById("kVol").textContent = fmtBytes(totRx);
    document.getElementById("kFails").textContent = `${totF} failures`;

    detected.forEach((d, idx) => {
      const live = map[d.name];
      const stI = selectedState[d.name] || { enabled: false };
      const bEl = document.getElementById("b-" + idx);
      if (!live) {
        if (bEl) { const b = nicBadge({}, stI); bEl.textContent = b.t; bEl.style.background = b.bg; bEl.style.color = b.fg; }
        return;
      }
      const rxEl = document.getElementById("rx-" + idx);
      const txEl = document.getElementById("tx-" + idx);
      const cdEl = document.getElementById("cd-" + idx);
      const ipEl = document.getElementById("ip-" + idx);
      const cb = document.getElementById("cb-" + idx);
      const cf = document.getElementById("cf-" + idx);
      if (rxEl) rxEl.textContent = live.rx_mbps.toFixed(1) + " M";
      if (txEl) txEl.textContent = live.tx_mbps.toFixed(1) + " M";
      const used = live.cap_used_bytes ?? (live.rx_bytes + live.tx_bytes);
      if (cdEl) cdEl.textContent = live.cap_bytes > 0
        ? `${fmtBytes(used)} / ${fmtBytes(live.cap_bytes)}`
        : `${live.active_conns} / ${fmtBytes(live.rx_bytes)}`;
      if (ipEl) ipEl.textContent = maskIp(live.ip);
      if (bEl) {
        const b = nicBadge(live, stI);
        bEl.textContent = b.t; bEl.style.background = b.bg; bEl.style.color = b.fg;
        bEl.title = live.failover ? "Health check failed — traffic routed to healthy links" : "";
      }
      const rttEl = document.getElementById("rtt-" + idx);
      if (rttEl) {
        if (live.latency_ms) { rttEl.style.display = "inline-block"; rttEl.textContent = live.latency_ms + "ms"; }
        else { rttEl.style.display = "none"; }
      }
      if (cb && cf) {
        if (live.cap_bytes > 0) {
          cb.classList.add("show");
          const pct = Math.min(100, (used / live.cap_bytes) * 100);
          cf.style.width = pct.toFixed(1) + "%";
          cf.style.background = pct >= 100 ? "var(--rose)" : (pct >= 80 ? "var(--amber)" : "var(--emerald)");
        } else cb.classList.remove("show");
      }
      const wv = document.getElementById("wv-" + idx);
      const wr = document.getElementById("wr-" + idx);
      if (live.failover) {
        if (wv) wv.textContent = "0x";
      } else if (autoWeight && live.weight) {
        if (wv) wv.textContent = live.weight + "x";
        if (wr) wr.value = live.weight;
      } else if (wv && stI.weight) {
        wv.textContent = stI.weight + "x";
      }
    });

    const sum = lastIfaces.filter(i => i.enabled).reduce((a, b) => a + b.rx_mbps + b.tx_mbps, 0);
    document.getElementById("splitSummary").textContent = running ? (sum > 0.05 ? `${sum.toFixed(1)} Mbps AGGREGATE` : "ACTIVE // IDLE") : "IDLE";

    renderSplitBar();
    drawSparklines();

    if (st.events && st.events.length > 0) {
      const prevLast = lastEvents.length > 0 ? lastEvents[lastEvents.length - 1] : null;
      const prevSig = prevLast ? (prevLast.ts + "|" + prevLast.message) : "";
      lastEvents = st.events;
      renderEvents();
      if (prevSig) {
        for (let i = st.events.length - 1; i >= 0; i--) {
          const ev = st.events[i];
          if ((ev.ts + "|" + ev.message) === prevSig) break;
          if (/hotplug|failover|recovered/i.test(ev.message)) {
            showToast(ev.message, ev.kind === "warn" ? "err" : "ok");
            break;
          }
        }
      }
    }
    lastActiveConns = st.active_conns || [];
    renderLiveConns();

    drawChart(lastIfaces);
  } catch (e) {}
}

let lastActiveConns = [];
let liveGrouped = true;
function setLiveGroup(g) {
  liveGrouped = g;
  document.getElementById("liveGrpBtn")?.classList.toggle("active", g);
  document.getElementById("liveRawBtn")?.classList.toggle("active", !g);
  renderLiveConns();
}
function setAppRuleAction(pattern, action, ifaceName) {
  rules = rules.filter(r => r.pattern.toLowerCase() !== pattern.toLowerCase());
  if (action !== "combine") {
    rules.push({ pattern, action, target_iface: action === "pin" ? (ifaceName || null) : null });
  }
  renderRules();
  renderLiveConns();
  pushUpdate();
  showToast(action === "combine" ? `${pattern}: Combine (All Links)` : (action === "pin" ? `Pinned ${pattern} → ${displayNicName(ifaceName)}` : `Blocked ${pattern}`), "ok");
}
function renderLiveConns() {
  const q = (document.getElementById("connFilter")?.value || "").trim().toLowerCase();
  const conns = q
    ? lastActiveConns.filter(c => c.host.toLowerCase().includes(q) || c.iface.toLowerCase().includes(q))
    : lastActiveConns;
  const lcc = document.getElementById("liveConnCount");
  if (lcc) lcc.textContent = conns.length;
  const rnb = document.getElementById("rulesNavBadge");
  if (rnb) {
    rnb.style.display = lastActiveConns.length > 0 ? "inline-block" : "none";
    rnb.textContent = String(lastActiveConns.length);
  }
  const lcl = document.getElementById("liveConnList");
  if (!lcl) return;
  if (conns.length === 0) {
    lcl.innerHTML = `<div class="dl-empty" style="min-height:130px;">
      <div style="font-weight:700;color:var(--text);">${q ? "No Matching Connections" : "No Active Connections"}</div>
      <div>${q ? "Try clearing the filter above." : "Start the engine and browse or download to inspect live routing."}</div>
    </div>`;
    return;
  }
  if (!liveGrouped) {
    lcl.innerHTML = conns.map(c => {
      const pat = extractRulePattern(c.host);
      const ifc = c.iface || "";
      return `<div style="display:flex;justify-content:space-between;align-items:center;gap:8px;padding:6px 9px;background:var(--bg);border:1px solid var(--line);border-radius:4px;font-family:var(--mono);font-size:11px;">
        <span style="color:var(--text);font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;flex:1;min-width:0;" title="${escHtml(c.host)}">${escHtml(c.host)}</span>
        <span style="color:var(--emerald);white-space:nowrap;">${escHtml(displayNicName(c.iface))}</span>
        <span style="color:var(--muted);white-space:nowrap;">↓${fmtBytes(c.rx_bytes)} ↑${fmtBytes(c.tx_bytes)} • ${c.age_sec}s</span>
        <span style="display:flex;gap:4px;flex-shrink:0;">
          <button class="chip-btn" title="Pin ${escHtml(pat)} to ${escHtml(ifc)}" data-pat="${escHtml(pat)}" data-ifc="${escHtml(ifc)}" onclick="quickRule(this.dataset.pat,'pin',this.dataset.ifc)">Pin</button>
          <button class="chip-btn" title="Block ${escHtml(pat)}" data-pat="${escHtml(pat)}" onclick="quickRule(this.dataset.pat,'block','')">Block</button>
        </span>
      </div>`;
    }).join("");
    return;
  }
  const groups = {};
  for (const c of conns) {
    const pat = extractRulePattern(c.host) || c.host;
    if (!groups[pat]) groups[pat] = { pat, count: 0, rx: 0, tx: 0, ifaces: new Set(), primaryIface: c.iface };
    const g = groups[pat];
    g.count += 1;
    g.rx += c.rx_bytes;
    g.tx += c.tx_bytes;
    if (c.iface) g.ifaces.add(c.iface);
  }
  const sorted = Object.values(groups).sort((a, b) => (b.rx + b.tx) - (a.rx + a.tx));
  lcl.innerHTML = sorted.map(g => {
    const existing = rules.find(r => r.pattern.toLowerCase() === g.pat.toLowerCase());
    const act = existing ? existing.action : "combine";
    const ifcList = Array.from(g.ifaces).map(displayNicName).join(", ");
    return `<div class="app-row">
      <div class="app-row-l">
        <div class="app-row-name"><span>${escHtml(g.pat)}</span><span class="badge" style="background:var(--surface-2);color:var(--muted);">${g.count} ${g.count === 1 ? "socket" : "sockets"}</span></div>
        <div class="app-row-sub">${escHtml(ifcList)} · ↓${fmtBytes(g.rx)} ↑${fmtBytes(g.tx)}</div>
      </div>
      <div class="seg" style="flex-shrink:0;">
        <button class="${act === "combine" ? "active" : ""}" data-pat="${escHtml(g.pat)}" onclick="setAppRuleAction(this.dataset.pat,'combine','')">Combine</button>
        <button class="${act === "pin" ? "active" : ""}" data-pat="${escHtml(g.pat)}" data-ifc="${escHtml(g.primaryIface || "")}" onclick="setAppRuleAction(this.dataset.pat,'pin',this.dataset.ifc)" title="Pin to ${escHtml(displayNicName(g.primaryIface))}">Pin</button>
        <button class="${act === "block" ? "active" : ""}" data-pat="${escHtml(g.pat)}" onclick="setAppRuleAction(this.dataset.pat,'block','')">Block</button>
      </div>
    </div>`;
  }).join("");
}

function renderSplitBar() {
  const track = document.getElementById("splitTrack");
  const leg = document.getElementById("splitLegend");
  if (!track || !leg) return;
  const colors = getColors();
  const enabled = detected
    .map((d, idx) => ({
      name: d.name,
      color: colors[idx % colors.length],
      st: selectedState[d.name],
      live: lastIfaces.find(i => i.name === d.name),
    }))
    .filter(x => x.st?.enabled);
  if (enabled.length === 0) {
    track.innerHTML = "";
    leg.textContent = "No active connections";
    return;
  }
  const liveSum = enabled.reduce((a, x) => a + ((x.live?.rx_mbps || 0) + (x.live?.tx_mbps || 0)), 0);
  const useLive = running && liveSum > 0.05;
  const total = useLive
    ? liveSum
    : enabled.reduce((a, x) => a + (x.live?.failover ? 0 : (x.st?.weight || 1)), 0);
  if (total <= 0) {
    track.innerHTML = "";
    leg.textContent = "All enabled connections in failover";
    return;
  }
  track.innerHTML = enabled.map(x => {
    const v = useLive ? ((x.live?.rx_mbps || 0) + (x.live?.tx_mbps || 0)) : (x.live?.failover ? 0 : (x.st?.weight || 1));
    const pct = (v / total) * 100;
    return `<div class="split-seg" style="width:${pct.toFixed(1)}%;background:${x.color};" title="${displayNicName(x.name)}: ${pct.toFixed(0)}%"></div>`;
  }).join("");
  leg.innerHTML = enabled.map(x => {
    const v = useLive ? ((x.live?.rx_mbps || 0) + (x.live?.tx_mbps || 0)) : (x.live?.failover ? 0 : (x.st?.weight || 1));
    const pct = (v / total) * 100;
    return `<span style="color:${x.color};margin-left:8px;">● ${displayNicName(x.name)} ${pct.toFixed(0)}%</span>`;
  }).join("");
}

function drawSparklines() {
  const colors = getColors();
  const store = mode === "tx" ? txHist : rxHist;
  detected.forEach((d, idx) => {
    const canvas = document.getElementById("sp-" + idx);
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    if (rect.width < 10 || rect.height < 6) return;
    const dpr = window.devicePixelRatio || 1;
    if (canvas.width !== Math.round(rect.width * dpr) || canvas.height !== Math.round(rect.height * dpr)) {
      canvas.width = Math.round(rect.width * dpr);
      canvas.height = Math.round(rect.height * dpr);
    }
    const ctx = canvas.getContext("2d");
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const w = rect.width, h = rect.height;
    ctx.clearRect(0, 0, w, h);
    const arr = store[d.name] || [];
    if (arr.length < 2) return;
    let maxV = 0.5;
    for (const v of arr) if (v > maxV) maxV = v;
    const c = colors[idx % colors.length];
    ctx.beginPath();
    arr.forEach((v, k) => {
      const x = (w * k) / (arr.length - 1);
      const y = h - 3 - ((h - 6) * Math.min(1, v / maxV));
      if (k === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
    });
    ctx.strokeStyle = c;
    ctx.lineWidth = 1.5;
    ctx.stroke();
    ctx.lineTo(w, h); ctx.lineTo(0, h); ctx.closePath();
    ctx.fillStyle = c + "22";
    ctx.fill();
  });
}

let logFilter = "all";
let lastEvents = [];
function setLogFilter(f) {
  logFilter = f;
  document.getElementById("logAllBtn")?.classList.toggle("active", f === "all");
  document.getElementById("logWarnBtn")?.classList.toggle("active", f === "warn");
  renderEvents();
}
function renderEvents() {
  const box = document.getElementById("dEv");
  if (!box || lastEvents.length === 0) return;
  const items = logFilter === "warn" ? lastEvents.filter(e => e.kind === "warn") : lastEvents;
  if (items.length === 0) {
    box.innerHTML = `<div class="ev"><span class="ev-t">--:--:--</span><span class="ev-t">No warnings recorded.</span></div>`;
    return;
  }
  box.innerHTML = items.slice().reverse().map(e =>
    `<div class="ev"><span class="ev-t">${escHtml(e.ts)}</span><span class="${e.kind === "warn" ? "ev-w" : "ev-i"}">${escHtml(e.message)}</span></div>`
  ).join("");
}

let pipeRafId = 0;
function shouldAnimatePipe() {
  const collapsed = document.getElementById("pipeSection")?.classList.contains("collapsed");
  const onOverview = document.getElementById("page-overview")?.classList.contains("active");
  return running && !document.hidden && !collapsed && onOverview;
}
function ensurePipeAnim() {
  if (!pipeRafId && shouldAnimatePipe()) {
    pipeRafId = requestAnimationFrame(loopPipe);
  }
}
function loopPipe() {
  pipeRafId = 0;
  if (!shouldAnimatePipe()) { drawPipeline(); return; }
  animPhase += 0.016;
  drawPipeline();
  pipeRafId = requestAnimationFrame(loopPipe);
}
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) { poll(); pollDownloads(); ensurePipeAnim(); }
});

async function checkUpdates(manual) {
  if (!invoke) return;
  const btn = document.getElementById("checkUpdateBtn");
  const sub = document.getElementById("updateStatus");
  if (btn && manual) { btn.disabled = true; btn.textContent = "Checking..."; }
  try {
    const res = await invoke("check_for_updates");
    if (res.has_update) {
      if (sub) sub.textContent = `Update available: v${res.latest_version} (current v${res.current_version})`;
      if (btn) {
        btn.textContent = `Get v${res.latest_version}`;
        btn.style.borderColor = "var(--emerald)";
        btn.style.color = "var(--emerald)";
        btn.onclick = () => window.open(res.release_url, "_blank");
      }
      if (manual) toast(`DualNet v${res.latest_version} available on GitHub`, "ok");
    } else {
      if (sub) sub.textContent = `v${res.current_version} — Up to date`;
      if (btn) btn.textContent = "Up to date";
      if (manual) toast(`You are on the latest version (v${res.current_version})`, "ok");
    }
  } catch (e) {
    if (manual) toast("Update check failed: " + e, "err");
    if (btn) btn.textContent = "Check Updates";
  } finally {
    if (btn) btn.disabled = false;
  }
}

const TOUR_STEPS = [
  {
    page: "overview",
    sel: ".rail",
    title: "1. Enable Uplinks & Strategy",
    text: "Toggle 2+ connections ON (Wi-Fi + 5G USB or Ethernet) and tune Share weights (1x–5x). Plugging in USB mid-session auto-joins in 5s.",
  },
  {
    page: "overview",
    sel: ".bar-center",
    title: "2. Pick Routing Mode & Start",
    text: "Use APP PROXY for tools (:1080), SYSTEM for browsers, or ALL APPS (TUN) for every Windows app & game — then click Start Engine.",
  },
  {
    page: "downloads",
    sel: "#dlUrl",
    title: "3. Turbo Multi-Segment Downloader",
    text: "Paste any direct .zip, .iso, or .exe URL to split byte ranges across all enabled links simultaneously with true Pause & Resume.",
  },
  {
    page: "rules",
    sel: "#rulePat",
    title: "4. Per-App Rules & Live Sockets",
    text: "Pin obs64.exe, chrome.exe, or *.bank.com to one uplink in 1 click, or hit Reset Connections to rebalance open apps immediately.",
  },
];
let tourIdx = 0;
let onbProfile = "speed";

function renderOnboardingNics() {
  const box = document.getElementById("onbNics");
  const cnt = document.getElementById("onbNicCount");
  const tip = document.getElementById("onbTip");
  const list = detected.filter(d => !d.is_virtual);
  if (cnt) cnt.textContent = list.length;
  if (tip) tip.style.display = list.length <= 1 ? "block" : "none";
  if (!box) return;
  if (list.length === 0) {
    box.innerHTML = `<div style="padding:12px;font-size:12px;color:var(--muted);text-align:center;">No physical adapters detected. Plug in Wi-Fi, Ethernet, or USB tethering and click Rescan.</div>`;
    return;
  }
  box.innerHTML = list.map((d, idx) => {
    const checked = selectedState[d.name]?.enabled !== false;
    return `<label class="onb-nic">
      <span class="onb-nic-l">
        <input type="checkbox" data-onb-nic="${escHtml(d.name)}" ${checked ? "checked" : ""} />
        <span class="onb-nic-name">${escHtml(d.name)}</span>
      </span>
      <span class="onb-nic-ip">${escHtml(maskIp(d.ip))}</span>
    </label>`;
  }).join("");
}

async function rescanOnboarding() {
  await loadInterfaces();
  renderOnboardingNics();
}

function selectOnbProfile(p) {
  onbProfile = p;
  ["speed", "gaming", "backup"].forEach(k => {
    document.getElementById("prof-" + k)?.classList.toggle("active", k === p);
  });
}

async function applyOnboardingAndStart() {
  let enabledN = 0;
  const cbs = document.querySelectorAll("[data-onb-nic]");
  cbs.forEach(cb => {
    const name = cb.getAttribute("data-onb-nic");
    if (selectedState[name]) selectedState[name].enabled = cb.checked;
    if (cb.checked) enabledN++;
  });
  if (cbs.length > 0 && enabledN === 0) {
    showToast("Select at least one uplink in onboarding first.");
    return;
  }
  const profLabel = onbProfile === "gaming" ? "All Apps & Gaming" : (onbProfile === "backup" ? "Save 5G Data" : "Max Speed");
  if (onbProfile === "gaming") {
    routeMode = "tun";
    strategy = "lowest_ping";
  } else if (onbProfile === "backup") {
    routeMode = "sys";
    strategy = "backup";
  } else {
    routeMode = "sys";
    strategy = "combine";
  }
  renderRouteMode();
  renderStrategy();
  renderNics(lastIfaces);
  pushUpdate();
  closeOnboarding();
  if (!running && enabledN > 0) {
    await toggleProxy();
    showToast(`Started ${profLabel} across ${enabledN} uplink${enabledN === 1 ? "" : "s"}`, "ok");
  } else {
    showToast(`Applied ${profLabel} profile`, "ok");
  }
}

function openOnboarding(force) {
  if (!force && localStorage.getItem("dualnet.toured") === "1") return;
  renderOnboardingNics();
  selectOnbProfile(onbProfile);
  document.getElementById("onbOverlay")?.classList.add("show");
}
function closeOnboarding() {
  document.getElementById("onbOverlay")?.classList.remove("show");
  try { localStorage.setItem("dualnet.toured", "1"); } catch {}
}
function startTour() {
  closeOnboarding();
  tourIdx = 0;
  document.getElementById("tourOverlay")?.classList.add("show");
  renderTourStep();
}
function endTour() {
  document.getElementById("tourOverlay")?.classList.remove("show");
  try { localStorage.setItem("dualnet.toured", "1"); } catch {}
  setPage("overview");
}
function nextTour() {
  if (tourIdx >= TOUR_STEPS.length - 1) { endTour(); return; }
  tourIdx++;
  renderTourStep();
}
function prevTour() {
  if (tourIdx > 0) { tourIdx--; renderTourStep(); }
}
function renderTourStep() {
  const s = TOUR_STEPS[tourIdx];
  setPage(s.page);
  document.getElementById("tourStep").textContent = `0${tourIdx + 1} / 0${TOUR_STEPS.length}`;
  document.getElementById("tourTitle").textContent = s.title;
  document.getElementById("tourText").textContent = s.text;
  document.getElementById("tourPrev").style.display = tourIdx === 0 ? "none" : "";
  document.getElementById("tourNext").textContent = tourIdx === TOUR_STEPS.length - 1 ? "Finish" : "Next";
  document.getElementById("tourDots").innerHTML = TOUR_STEPS.map((_, i) =>
    `<span class="tour-dot ${i === tourIdx ? "on" : ""}"></span>`
  ).join("");
  requestAnimationFrame(() => {
    const el = document.querySelector(s.sel);
    const ring = document.getElementById("tourRing");
    const pop = document.getElementById("tourPop");
    if (!el || !ring || !pop) return;
    const r = el.getBoundingClientRect();
    const pad = 6;
    ring.style.left = Math.max(4, r.left - pad) + "px";
    ring.style.top = Math.max(4, r.top - pad) + "px";
    ring.style.width = Math.min(window.innerWidth - 8, r.width + pad * 2) + "px";
    ring.style.height = Math.min(window.innerHeight - 8, r.height + pad * 2) + "px";
    const popW = 320, popH = 165;
    let left = r.right + 16;
    let top = r.top;
    if (left + popW > window.innerWidth - 12) left = Math.max(12, r.left);
    if (r.width > window.innerWidth * 0.5 || r.top < 80) {
      top = Math.min(window.innerHeight - popH - 14, r.bottom + 14);
      left = Math.min(window.innerWidth - popW - 14, Math.max(14, r.left));
    } else if (top + popH > window.innerHeight - 14) {
      top = window.innerHeight - popH - 14;
    }
    pop.style.left = left + "px";
    pop.style.top = top + "px";
  });
}
window.addEventListener("keydown", (e) => {
  const inTour = document.getElementById("tourOverlay")?.classList.contains("show");
  if (e.key === "Escape") {
    if (inTour) endTour();
    else if (document.getElementById("onbOverlay")?.classList.contains("show")) closeOnboarding();
  } else if (inTour && e.key === "ArrowRight") {
    nextTour();
  } else if (inTour && e.key === "ArrowLeft") {
    prevTour();
  }
});

const dlPageEl = document.getElementById("page-downloads");
if (dlPageEl) {
  dlPageEl.addEventListener("dragover", (e) => {
    e.preventDefault();
    const tb = dlPageEl.querySelector(".dl-toolbar");
    if (tb) tb.style.borderColor = "var(--emerald)";
  });
  dlPageEl.addEventListener("dragleave", () => {
    const tb = dlPageEl.querySelector(".dl-toolbar");
    if (tb) tb.style.borderColor = "var(--line)";
  });
  dlPageEl.addEventListener("drop", (e) => {
    e.preventDefault();
    const tb = dlPageEl.querySelector(".dl-toolbar");
    if (tb) tb.style.borderColor = "var(--line)";
    const raw = (e.dataTransfer?.getData("text/uri-list") || e.dataTransfer?.getData("text/plain") || "").trim();
    const first = raw.split(/\r?\n/).find(l => /^https?:\/\//i.test(l.trim()));
    if (first) {
      const inp = document.getElementById("dlUrl");
      if (inp) inp.value = first.trim();
      startTurboDownload();
    } else if (raw) {
      showToast("Drop a direct http(s):// file link to download.");
    }
  });
}

window.addEventListener("resize", () => { drawChart(lastIfaces); drawPipeline(); });
loadInterfaces().then(async () => {
  setTimeout(() => checkUpdates(false), 3000);
  setTimeout(() => openOnboarding(false), 450);
  poll();
  pollDownloads();
  setInterval(() => { if (!document.hidden) { poll(); pollDownloads(); } }, 1000);
  drawPipeline();
  ensurePipeAnim();
  try {
    if (invoke) {
      bootEnabled = await invoke("get_auto_start_status");
      renderBootBtn();
      if (await invoke("take_auto_start_tun")) {
        routeMode = "tun";
        renderRouteMode();
        toggleProxy();
      } else if (autoConnect && !running) {
        toggleProxy();
      }
    }
  } catch (e) {}
});
