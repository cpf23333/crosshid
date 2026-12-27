// 悬浮窗宿主页面：按 overlay.toml 布局为每个片区实例创建 canvas + Worker。


const CHDL_WORKER_URL = URL.createObjectURL(new Blob([document.getElementById("chdl-worker").textContent], { type: "text/javascript" }));
const invoke = window.__TAURI__.core.invoke;
const root = document.getElementById("root");
const dpr = window.devicePixelRatio || 1;
const FRAME_TIMEOUT_MS = 100;
// 首次 init 要编译 wasm + 第一帧渲染，冷启动可能超过 100 ms；单独给宽限。
const INIT_TIMEOUT_MS = 3000;
const MAX_RESTARTS = 1;
const LAYOUT_POLL_MS = 1500;

const views = [];
let catalog = [];
let lastLayoutJson = "";

class RegionView {
  constructor(spec, inst) {
    this.spec = spec;
    this.regionId = spec.regionId;
    this.instanceId = inst.id;
    const [x, y, w, h] = inst.rect;
    this.w = w;
    this.h = h;
    this.caps = [];
    this.worker = null;
    this.restarts = 0;
    this.timer = null;
    this.hasFrame = false;

    this.canvas = document.createElement("canvas");
    this.canvas.className = "region";
    this.canvas.style.left = `${x}px`;
    this.canvas.style.top = `${y}px`;
    this.canvas.style.width = `${w}px`;
    this.canvas.style.height = `${h}px`;
    this.canvas.width = Math.floor(w * dpr);
    this.canvas.height = Math.floor(h * dpr);
    this.ctx = this.canvas.getContext("2d");
    this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    root.appendChild(this.canvas);

    this.canvas.addEventListener("pointerdown", (e) => this.pointer(1, e));
    this.canvas.addEventListener("pointerup", (e) => this.pointer(2, e));
    this.canvas.addEventListener("pointermove", (e) => this.pointer(3, e));
    this.canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        this.pointer(4, e);
      },
      { passive: false }
    );

    this.tickTimer = setInterval(() => {
      if (this.worker && this.hasFrame) {
        this.worker.postMessage({ type: "tick", now_ms: Date.now() });
        this.arm();
      }
    }, 500);

    this.paint(`${spec.name} 加载中…`);
  }

  destroy() {
    clearInterval(this.tickTimer);
    clearTimeout(this.timer);
    if (this.worker) this.worker.terminate();
    this.worker = null;
    this.canvas.remove();
  }

  paint(text, bad = false) {
    const { ctx } = this;
    ctx.clearRect(0, 0, this.w, this.h);
    ctx.fillStyle = bad ? "rgba(80,0,0,0.9)" : "rgba(24,24,24,0.85)";
    ctx.beginPath();
    ctx.roundRect(1, 1, this.w - 2, this.h - 2, 8);
    ctx.fill();
    ctx.fillStyle = "#fff";
    ctx.font = '12px "Microsoft YaHei UI", "Segoe UI", sans-serif';
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    const lines = [];
    for (let i = 0; i < text.length && lines.length < 4; i += 26) {
      lines.push(text.slice(i, i + 26));
    }
    lines.forEach((line, i) => ctx.fillText(line, 8, 22 + i * 15));
  }

  async start() {
    try {
      const asset = await invoke("asset.read", {
        pack: this.spec.pack,
        path: this.spec.wasm,
      });
      const bin = atob(asset.base64 || "");
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      this.wasm = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
      this.spawn();
    } catch (e) {
      this.paint("asset error: " + e, true);
    }
  }

  spawn() {
    if (this.worker) this.worker.terminate();
    const worker = new Worker(CHDL_WORKER_URL);
    this.worker = worker;
    worker.onmessage = (e) => {
      const msg = e.data;
      if (msg.type === "frame") {
        clearTimeout(this.timer);
        this.renderFrame(msg);
      } else if (msg.type === "error") {
        clearTimeout(this.timer);
        this.paint("worker error: " + msg.message, true);
      }
    };
    worker.onerror = (e) => {
      clearTimeout(this.timer);
      this.paint("worker error: " + (e.message || "unknown"), true);
    };
    this.hasFrame = false;
    this.arm(INIT_TIMEOUT_MS);
    worker.postMessage({ type: "init", wasm: this.wasm, w: this.w, h: this.h, dpr });
    this.postState();
  }

  postState() {
    if (!this.worker) return;
    const state = new TextEncoder().encode(JSON.stringify(this.caps));
    this.worker.postMessage({ type: "state", state });
    // Only a post-init state update should re-arm the frame timeout. During init,
    // refreshState() runs every 2s; re-arming the 3s init timeout there would keep
    // postponing it forever when the guest never returns its first frame.
    if (this.hasFrame) this.arm(FRAME_TIMEOUT_MS);
  }

  setCaps(caps) {
    this.caps = caps || [];
    this.postState();
  }

  arm(ms = FRAME_TIMEOUT_MS) {
    clearTimeout(this.timer);
    this.timer = setTimeout(() => this.onTimeout(), ms);
  }

  onTimeout() {
    if (!this.worker) return;
    this.worker.terminate();
    this.worker = null;
    if (this.restarts < MAX_RESTARTS) {
      this.restarts += 1;
      this.paint(this.hasFrame ? "worker 超时，重启中…" : "worker 初始化超时，重启中…", true);
      this.spawn();
    } else {
      this.paint(
        this.hasFrame ? "worker 渲染超时（可能死循环）" : "worker 初始化超时（wasm 未响应）",
        true
      );
    }
  }

  renderFrame(msg) {
    try {
      const commands = parse(new Uint8Array(msg.dl)).commands;
      const actions = parseActions(new Uint8Array(msg.actions));
      this.ctx.clearRect(0, 0, this.w, this.h);
      draw(this.ctx, commands);
      this.hasFrame = true;
      for (const a of actions) this.runAction(a);
    } catch (err) {
      this.paint("display list error: " + err.message, true);
    }
  }

  runAction(a) {
    if (!this.spec.actions || !this.spec.actions.some((x) => String(x.id) === String(a.id))) {
      console.warn("未声明的 action，忽略", this.regionId, a);
      return;
    }
    invoke("overlay.action", {
      regionId: this.regionId,
      actionId: a.id,
      value: a.value,
    })
      .then(() => refreshState())
      .catch((e) => console.error("overlay_action:", e));
  }

  pointer(kind, e) {
    if (!this.worker) return;
    const rect = this.canvas.getBoundingClientRect();
    this.worker.postMessage({
      type: "pointer",
      pointer: {
        kind,
        x: e.clientX - rect.left,
        y: e.clientY - rect.top,
        button: e.button || 0,
        wheel: e.deltaY || 0,
      },
    });
    this.arm(this.hasFrame ? FRAME_TIMEOUT_MS : INIT_TIMEOUT_MS);
  }
}

function showEmpty(text = "在主窗口编辑器里添加悬浮窗片区") {
  const canvas = document.createElement("canvas");
  canvas.className = "region empty";
  canvas.style.left = "0";
  canvas.style.top = "0";
  canvas.width = Math.floor(window.innerWidth * dpr);
  canvas.height = Math.floor(window.innerHeight * dpr);
  canvas.style.width = `${window.innerWidth}px`;
  canvas.style.height = `${window.innerHeight}px`;
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = "rgba(24,24,24,0.7)";
  ctx.beginPath();
  ctx.roundRect(2, 2, window.innerWidth - 4, window.innerHeight - 4, 10);
  ctx.fill();
  ctx.fillStyle = "#fff";
  ctx.font = '13px "Microsoft YaHei UI", "Segoe UI", sans-serif';
  ctx.fillText(text, 12, 28);
  root.appendChild(canvas);
}

function specOf(pack, region) {
  return catalog.find((c) => c.pack === pack && c.region === region);
}

function destroyViews() {
  for (const v of views.splice(0)) v.destroy();
  for (const el of root.querySelectorAll("canvas.empty")) el.remove();
}

function applyLayout(layout) {
  destroyViews();
  if (!layout.regions || layout.regions.length === 0) {
    showEmpty();
    return;
  }
  for (const inst of layout.regions) {
    const spec = specOf(inst.pack, inst.region);
    if (!spec) {
      console.warn("布局引用了不存在的片区", inst);
      continue;
    }
    const view = new RegionView(spec, inst);
    views.push(view);
    view.start();
  }
  if (views.length === 0) {
    showEmpty("布局引用的片区不存在（设备包可能被删了）");
    return;
  }
  refreshState();
}

async function refreshState() {
  try {
    const states = await invoke("overlay.state");
    for (const s of states) {
      for (const v of views) {
        if (v.regionId === s.regionId) v.setCaps(s.caps);
      }
    }
  } catch (e) {
    console.error("overlay_state:", e);
  }
}

async function refreshLayout() {
  try {
    const layout = await invoke("overlay.get");
    const json = JSON.stringify(layout);
    if (json === lastLayoutJson) return;
    lastLayoutJson = json;
    applyLayout(layout);
  } catch (e) {
    console.error("overlay_get:", e);
  }
}

async function bootstrap() {
  try {
    catalog = await invoke("overlay.catalog");
  } catch (e) {
    console.error("overlay_catalog:", e);
    catalog = [];
  }
  await refreshLayout();
  setInterval(refreshLayout, LAYOUT_POLL_MS);
  setInterval(refreshState, 2000);
}

document.getElementById("drag").addEventListener("pointerdown", () => {
  invoke("overlay.startDrag").catch((e) => console.error("drag:", e));
});

bootstrap();
