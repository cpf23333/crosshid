// CrossHid 前端（最小化：原生 JS，无框架、无构建步骤）。
//
// 只做两件事：把能力渲染成控件、把用户操作转成 invoke。
// 所有协议/安全逻辑都在 Rust 侧，前端拿不到原始字节。

const invoke = window.__TAURI__.core.invoke;

const devicesEl = document.getElementById("devices");
const panelEl = document.getElementById("panel");
const statusEl = document.getElementById("status");

let currentPack = null;

function setStatus(text, isError = false) {
  statusEl.textContent = text;
  statusEl.classList.toggle("error", isError);
}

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
    devicesEl.innerHTML = '<p class="empty">没有找到设备包</p>';
    setStatus("未发现设备包：请把 devices/ 放在程序目录或用 --pack 指定", true);
    return;
  }
  for (const p of packs) {
    const card = document.createElement("button");
    card.className = "device";
    card.innerHTML = `
      <span class="d-name">${p.name}</span>
      <span class="d-meta">${p.vendor} ${p.model} · ${p.readable ? "可回读" : "只写"}</span>
    `;
    card.onclick = () => selectPack(p, card);
    devicesEl.appendChild(card);
  }
  setStatus(`已加载 ${packs.length} 个设备包`);
  // 默认选中第一个设备，省掉一次点击
  const first = devicesEl.querySelector(".device");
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
    if (cap.kind === "write" || cap.kind === "read_write") {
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
