// CrossHid 前端（最小化：原生 JS，无框架、无构建步骤）。
//
// 只做两件事：把能力渲染成控件、把用户操作转成 invoke。
// 所有协议/安全逻辑都在 Rust 侧，前端拿不到原始字节。

const invoke = window.__TAURI__.core.invoke;

const devicesEl = document.getElementById("devices");
const panelEl = document.getElementById("device-view");
const statusEl = document.getElementById("status");

let currentPack = null;

function setStatus(text, isError = false) {
  statusEl.textContent = text;
  statusEl.classList.toggle("error", isError);
}

// 前端出错要能看见：写状态栏并把错误放进窗口标题（截图/无人值守时也能看到）
window.addEventListener("error", (e) => {
  setStatus("JS 错误: " + e.message, true);
  document.title = "ERR: " + e.message;
});
window.addEventListener("unhandledrejection", (e) => {
  const msg = e.reason && e.reason.message ? e.reason.message : String(e.reason);
  setStatus("JS 异常: " + msg, true);
  document.title = "ERR: " + msg;
});

async function loadDevices() {
  let packs = [];
  try {
    packs = await invoke("packs");
  } catch (e) {
    setStatus("读取设备失败: " + e, true);
    return;
  }
  devicesEl.innerHTML = "";
  if (packs.length === 0) {
    let dir = "";
    try {
      dir = await invoke("devices_dir");
    } catch (_) {
      /* 忽略 */
    }
    devicesEl.innerHTML = '<p class="empty">没有找到设备包</p>';
    setStatus(
      dir
        ? `未发现设备包：请把设备包放到 ${dir}（每个设备一个子目录，含 device.toml）`
        : "未发现设备包：请先在设置里指定数据目录",
      true
    );
    return;
  }
  for (const p of packs) {
    const supported = p.supportedHere !== false;
    const card = document.createElement("button");
    card.className = "device" + (supported ? "" : " disabled");
    card.title = supported ? "" : p.unsupportedReason || "当前系统不支持该设备包";
    card.innerHTML = `
      <span class="d-name">${p.name}</span>
      <span class="d-meta" title="${supported ? (p.readable ? "设备可回读：显示实时值" : "设备只写：读不到当前状态，显示本程序上次设置") : "当前系统不支持"}">${p.vendor} ${p.model} · ${supported ? (p.readable ? "可回读" : "只写 · 显示上次设置") : "当前系统不支持"}</span>
    `;
    card.onclick = supported
      ? () => selectPack(p, card)
      : () => setStatus(p.unsupportedReason || "当前系统不支持该设备包", true);
    devicesEl.appendChild(card);
  }
  setStatus(`已加载 ${packs.length} 个设备包`);
  // 默认选中第一个当前系统支持的设备，省掉一次点击
  const first = devicesEl.querySelector(".device:not(.disabled)");
  if (first) first.click();
}

async function selectPack(pack, card) {
  currentPack = pack;
  for (const el of devicesEl.querySelectorAll(".device")) el.classList.remove("active");
  card.classList.add("active");

  // 设备包自带界面且声明 mode="replace" → 嵌进右侧面板（子 Webview，独立沙箱）
  // 若设备包声明 mode="generic"（希望保持统一外观），则走下面的通用渲染器
  if (pack.hasUi && pack.uiMode !== "generic") {
    panelEl.innerHTML = '<p class="empty">设备界面加载中…</p>';
    try {
      await invoke("open_device_ui", { packId: pack.id });
      setStatus(`已加载 ${pack.name} 的设备界面（沙箱内）`);
    } catch (e) {
      setStatus("设备界面打开失败: " + e, true);
      panelEl.innerHTML = `<p class="empty">设备界面打开失败：${e}</p>`;
    }
    return;
  }

  // 无自带界面（或设备包要求用统一外观）→ 关闭嵌入，用通用渲染器
  try { await invoke("close_device_ui"); } catch (_) {}
  panelEl.innerHTML = '<p class="empty">读取能力…</p>';
  let caps = [];
  try {
    caps = await invoke("capabilities", { packId: pack.id });
  } catch (e) {
    setStatus("读取能力失败: " + e, true);
    return;
  }
  renderCaps(pack, caps);
}

function renderCaps(pack, caps) {
  panelEl.innerHTML = "";
  const head = document.createElement("div");
  head.className = "panel-head";
  head.innerHTML = `<h2>${pack.name}</h2>
    <span class="d-meta">${pack.readable ? "可回读：显示实时值" : "只写设备：显示上次设置值"}</span>`;

  panelEl.appendChild(head);

  if (caps.length === 0) {
    panelEl.innerHTML += '<p class="empty">该设备包没有声明能力</p>';
    return;
  }

  for (const cap of caps) {
    panelEl.appendChild(renderCap(pack, cap));
  }
}

function renderCap(pack, cap) {
  const row = document.createElement("div");
  row.className = "cap";

  const label = document.createElement("div");
  label.className = "cap-label";
  label.innerHTML = `<strong>${cap.name}</strong>
    <span class="kind">${cap.kind}</span>
    ${cap.hint ? `<span class="hint">${cap.hint}</span>` : ""}`;
  row.appendChild(label);

  const control = document.createElement("div");
  control.className = "cap-control";

  if (cap.kind === "listen") {
    const v = document.createElement("span");
    v.className = "value";
    v.dataset.listenKey = `${pack.id}:${cap.key}`;
    v.dataset.unit = cap.unit || "";
    v.textContent = cap.value == null ? "—" : `${cap.value}${cap.unit || ""}`;
    control.appendChild(v);
  } else if (cap.choices.length > 0) {
    // 有名字的枚举 → 下拉框
    const sel = document.createElement("select");
    for (const c of cap.choices) {
      const o = document.createElement("option");
      o.value = c.value;
      o.textContent = c.label;
      if (cap.value != null && Number(c.value) === Number(cap.value)) o.selected = true;
      sel.appendChild(o);
    }
    sel.onchange = () => applyChoice(pack, cap, Number(sel.value), sel);
    control.appendChild(sel);
  } else if (cap.min != null && cap.max != null) {
    // 数值区间 → 滑杆
    const range = document.createElement("input");
    range.type = "range";
    range.min = cap.min;
    range.max = cap.max;
    range.step = 1;
    range.value = cap.value != null ? cap.value : cap.min;
    const out = document.createElement("span");
    out.className = "value";
    out.textContent = range.value;
    range.oninput = () => (out.textContent = range.value);
    range.onchange = () => applyNumber(pack, cap, Number(range.value), out);
    control.appendChild(range);
    control.appendChild(out);
  } else {
    const btn = document.createElement("button");
    btn.textContent = "执行";
    btn.onclick = () => applyAction(pack, cap, {});
    control.appendChild(btn);
  }

  row.appendChild(control);
  return row;
}

async function applyChoice(pack, cap, value, sel) {
  setStatus(`正在设置 ${cap.name} → ${sel.options[sel.selectedIndex].text}…`);
  try {
    if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame) {
      let vars = {};
      vars[capParamName(cap)] = value;
      await invoke("do_action", { packId: pack.id, cap: cap.key, vars });
    } else {
      await invoke("set_value", { packId: pack.id, cap: cap.key, value });
    }
    setStatus(`${cap.name} 已更新`);
  } catch (e) {
    setStatus(`${cap.name} 失败: ${e}`, true);
  }
}

async function applyNumber(pack, cap, value, out) {
  try {
    // 固定帧的参数（如键盘亮度）走 action 路径：这类能力要在帧里带上别的参数，
    // 不能当成"读寄存器 → 改字节 → 写回"的 set 处理（那个路径只适用于可读设备）
    if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame && cap.param) {
      const vars = {};
      vars[cap.param] = value;
      await invoke("do_action", { packId: pack.id, cap: cap.key, vars });
      out.textContent = String(value);
      setStatus(`${cap.name} → ${value}`);
      return;
    }
    const v = await invoke("set_value", { packId: pack.id, cap: cap.key, value });
    out.textContent = v;
    setStatus(`${cap.name} → ${v}`);
  } catch (e) {
    setStatus(`${cap.name} 失败: ${e}`, true);
  }
}

async function applyAction(pack, cap, vars) {
  try {
    await invoke("do_action", { packId: pack.id, cap: cap.key, vars });
    setStatus(`${cap.name} 已执行`);
  } catch (e) {
    setStatus(`${cap.name} 失败: ${e}`, true);
  }
}

/// 参数名从能力声明来（后端保证 param 存在）
function capParamName(cap) {
  return cap.param || "value";
}

// ---- listen 能力轮询：设备主动推送，值随时会变 ----
async function pollListen() {
  const nodes = document.querySelectorAll("[data-listen-key]");
  if (nodes.length === 0) return;
  try {
    const vals = await invoke("listen_values");
    for (const el of nodes) {
      const v = vals[el.dataset.listenKey];
      el.textContent = v == null ? "—" : `${v}${el.dataset.unit || ""}`;
    }
  } catch (_) {
    // 轮询失败静默，不打断用户
  }
}
setInterval(pollListen, 2000);

loadDevices();

// ---- 设置：数据目录 ----
// 设备包、state.toml、backup 都在数据目录下。
// 用面板内视图而不是弹层：设备界面是**原生子 Webview**，DOM 弹层会被它盖住。
const deviceView = document.getElementById("device-view");
const settingsView = document.getElementById("settings-view");
const sPath = document.getElementById("settings-path");
const sSource = document.getElementById("settings-source");
const sResult = document.getElementById("settings-result");
const sNote = document.getElementById("settings-note");
const sApply = document.getElementById("settings-apply");

function escapeHtml(s) {
  return String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
}

function renderResult(lines) {
  sResult.hidden = lines.length === 0;
  sResult.innerHTML = lines.map(([cls, text]) => `<div class="${cls}">${escapeHtml(text)}</div>`).join("");
}

async function openSettings() {
  try {
    // 先关掉设备子 Webview，否则它会盖在设置面板上面
    await invoke("close_device_ui").catch(() => {});
    settingsView.hidden = false;
    deviceView.hidden = true;
    const s = await invoke("settings_get");
    sPath.value = s.dataDir;
    sSource.textContent = `来源：${s.source} · 设备包 ${s.packCount} 个 · 配置文件 ${s.settingsFile}`;
    sNote.textContent = s.envOverride
      ? "⚠ 环境变量 CROSSHID_DATA_DIR 正在覆盖配置，这里保存的路径不会生效。"
      : "";
    sApply.disabled = !!s.envOverride;
    renderResult([]);
    sPath.focus();
    setStatus("设置：修改数据目录后需要重启程序");
  } catch (e) {
    setStatus("读取设置失败: " + e, true);
  }
}

async function closeSettings() {
  settingsView.hidden = true;
  deviceView.hidden = false;
  const card = [...devicesEl.children].find((el) => el.classList.contains("active"));
  if (currentPack && card) {
    await selectPack(currentPack, card);
  } else {
    deviceView.innerHTML = '<p class="empty">从左侧选择一个设备</p>';
    setStatus("就绪");
  }
}

// 托盘「设置…」通过标志位 + 轮询触发（CSP 禁止 eval）
window.__openSettings = openSettings;
document.getElementById("open-settings").onclick = openSettings;
document.getElementById("settings-cancel").onclick = closeSettings;

document.getElementById("settings-scan").onclick = async () => {
  renderResult([["hint", "正在校验…"]]);
  try {
    const r = await invoke("settings_scan", { path: sPath.value });
    const lines = [];
    if (r.packs.length > 0) lines.push(["ok", `找到 ${r.packs.length} 个设备包`]);
    if (r.error) lines.push(["bad", r.error]);
    for (const p of r.packs) {
      lines.push(
        p.error
          ? ["bad", `✗ ${p.id || "(无法解析)"}  ${p.error}`]
          : [
              "ok",
              `✓ ${p.name}  ${p.id}  v${p.version}  ${p.readable ? "可回读" : "只写"}`,
            ]
      );
    }
    lines.push(["hint", `设备包目录：${r.devicesDir}`]);
    lines.push([
      "hint",
      r.stateFile
        ? "该目录已有 state.toml（沿用，不会被覆盖）"
        : "该目录还没有 state.toml（应用时会从当前目录复制一份，原文件保留）",
    ]);
    renderResult(lines);
  } catch (e) {
    renderResult([["bad", String(e)]]);
  }
};

document.getElementById("settings-open").onclick = async () => {
  try {
    await invoke("settings_open_dir", { path: sPath.value });
  } catch (e) {
    renderResult([["bad", String(e)]]);
  }
};

async function applySettings(applyFn) {
  try {
    const r = await applyFn();
    const lines = [["ok", `已保存：数据目录 ${r.dataDir}`]];
    if (r.migratedState) lines.push(["hint", r.migratedState]);
    lines.push(["hint", `设备包 ${r.packCount} 个`]);
    if (r.changed) {
      lines.push(["hint", "目录已变更，正在重启以重新加载设备包…"]);
      renderResult(lines);
      setTimeout(() => {
        invoke("app_restart").catch(() => {});
      }, 900);
    } else {
      renderResult(lines);
      sNote.textContent = "目录没变，无需重启。";
    }
  } catch (e) {
    renderResult([["bad", String(e)]]);
  }
}

sApply.onclick = () => applySettings(() => invoke("settings_apply", { path: sPath.value }));
document.getElementById("settings-reset").onclick = () => applySettings(() => invoke("settings_reset"));

// ---- 悬浮窗编辑器 ----
const overlayView = document.getElementById("overlay-view");
const ovCatalogEl = document.getElementById("overlay-catalog");
const ovStage = document.getElementById("overlay-stage");
const ovResult = document.getElementById("overlay-result");
const ovSave = document.getElementById("overlay-save");
let ovCatalog = [];
let ovLayout = null;
let ovSeq = 0;

function ovPaintResult(text) {
  ovResult.hidden = !text;
  ovResult.textContent = text || "";
}

function ovStageSize() {
  return [ovLayout.window.width, ovLayout.window.height];
}

function ovPositionBox(box, inst) {
  const [x, y, w, h] = inst.rect;
  box.style.left = `${x}px`;
  box.style.top = `${y}px`;
  box.style.width = `${w}px`;
  box.style.height = `${h}px`;
}

function ovClamp(inst) {
  const [W, H] = ovStageSize();
  let [x, y, w, h] = inst.rect;
  w = Math.max(16, Math.min(W, w));
  h = Math.max(16, Math.min(H, h));
  x = Math.max(0, Math.min(W - w, x));
  y = Math.max(0, Math.min(H - h, y));
  inst.rect = [x, y, w, h];
}

function ovRender() {
  const [W, H] = ovStageSize();
  ovStage.style.width = `${W}px`;
  ovStage.style.height = `${H}px`;
  ovStage.innerHTML = "";

  for (const inst of ovLayout.regions) {
    const spec = ovCatalog.find((c) => c.pack === inst.pack && c.region === inst.region);
    const box = document.createElement("div");
    box.className = "ov-box";
    ovPositionBox(box, inst);
    box.innerHTML = `<div class="ov-label">${escapeHtml(spec ? spec.name : `${inst.pack}::${inst.region}`)}</div><div class="ov-resize" title="缩放"></div>`;
    ovStage.appendChild(box);
    ovBindDrag(box, inst);
  }
}

function ovBindDrag(box, inst) {
  const label = box.querySelector(".ov-label");
  const handle = box.querySelector(".ov-resize");

  label.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const start = { x: e.clientX, y: e.clientY, rect: [...inst.rect] };
    const move = (ev) => {
      inst.rect = [start.rect[0] + ev.clientX - start.x, start.rect[1] + ev.clientY - start.y, start.rect[2], start.rect[3]];
      ovClamp(inst);
      ovPositionBox(box, inst);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  });

  handle.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const start = { x: e.clientX, y: e.clientY, rect: [...inst.rect] };
    const move = (ev) => {
      inst.rect = [start.rect[0], start.rect[1], start.rect[2] + ev.clientX - start.x, start.rect[3] + ev.clientY - start.y];
      ovClamp(inst);
      ovPositionBox(box, inst);
    };
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  });
}

function ovAddRegion(spec) {
  const [W, H] = ovStageSize();
  const w = spec.size ? spec.size[0] : 180;
  const h = spec.size ? spec.size[1] : 80;
  const n = ovLayout.regions.length;
  ovLayout.regions.push({
    id: `r${++ovSeq}`,
    pack: spec.pack,
    region: spec.region,
    rect: [Math.min(8 + n * 8, W - w), Math.min(8 + n * 8, H - h), w, h],
  });
  ovRender();
}

function ovRenderCatalog() {
  ovCatalogEl.innerHTML = "";
  if (ovCatalog.length === 0) {
    ovCatalogEl.innerHTML = '<span class="hint">没有设备包声明 [ui.overlay.*] 片区。</span>';
    return;
  }
  for (const spec of ovCatalog) {
    const b = document.createElement("button");
    b.className = "ghost";
    b.textContent = `+ ${spec.name}`;
    b.title = `${spec.pack}::${spec.region}`;
    b.onclick = () => ovAddRegion(spec);
    ovCatalogEl.appendChild(b);
  }
}

async function openOverlayEditor() {
  try {
    await invoke("close_device_ui").catch(() => {});
    deviceView.hidden = true;
    settingsView.hidden = true;
    overlayView.hidden = false;
    ovCatalog = await invoke("overlay_catalog");
    ovLayout = await invoke("overlay_get");
    if (!ovLayout.window) ovLayout.window = { width: 420, height: 160, topmost: true, interactive: true, opacity: 1 };
    ovSeq = ovLayout.regions.length;
    ovPaintResult("");
    ovRenderCatalog();
    ovRender();
    setStatus("悬浮窗编辑器：拖动/缩放片区，保存后生效");
  } catch (e) {
    setStatus("打开悬浮窗编辑器失败: " + e, true);
  }
}

function closeOverlayEditor() {
  overlayView.hidden = true;
  deviceView.hidden = false;
  const card = [...devicesEl.children].find((el) => el.classList.contains("active"));
  if (currentPack && card) selectPack(currentPack, card);
  else setStatus("就绪");
}

ovSave.onclick = async () => {
  try {
    for (const inst of ovLayout.regions) ovClamp(inst);
    await invoke("overlay_save", { layout: ovLayout });
    ovPaintResult("已保存 overlay.toml");
    setStatus("悬浮窗布局已保存");
  } catch (e) {
    ovPaintResult("保存失败: " + e);
    setStatus("悬浮窗保存失败: " + e, true);
  }
};

document.getElementById("open-overlay").onclick = openOverlayEditor;
document.getElementById("overlay-cancel").onclick = closeOverlayEditor;

// 托盘「设置…」→ 后端置标志位，这里定时取走
async function pollUiRequest() {
  try {
    const req = await invoke("ui_take_request");
    if (req === "settings") openSettings();
    if (req === "overlay") openOverlayEditor();
  } catch (e) {
    setStatus("设置轮询失败: " + e, true);
    document.title = "POLLERR: " + e;
  }
}
setInterval(pollUiRequest, 700);
