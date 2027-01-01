import { Image, Scroll, Text, View, WebView, effect, host, mount, signal } from "nsh";
import {
  ColorArea,
  ColorField,
  ColorPicker,
  ColorSlider,
  ColorSwatch,
  Input,
  ResizablePanel,
  ResizablePanelGroup,
} from "nsh/base";
import { Application, Tray, Window, currentWindow } from "nsh/desktop";
import { Area, Grid, Line, Plot, PlotAxis } from "nsh/base/plot";
import trayBattery000 from "./tray-battery-000.png";
import trayBattery020 from "./tray-battery-020.png";
import trayBattery040 from "./tray-battery-040.png";
import trayBattery060 from "./tray-battery-060.png";
import trayBattery080 from "./tray-battery-080.png";
import trayBattery100 from "./tray-battery-100.png";
import trayBatteryUnknown from "./tray-battery-unknown.png";

// Same 32px battery glyph as the former Tauri tray (crosshid::tray::battery_rgba),
// sampled every 20 % (5 % steps were indistinguishable at 16–24 px). NSH's
// Tray.set takes a bundled image; raw data: URLs do not load as the tray icon.
const trayBatteryByStep = [
  trayBattery000, trayBattery020, trayBattery040,
  trayBattery060, trayBattery080, trayBattery100,
];
function trayBatteryIcon(pct: number) {
  if (!Number.isFinite(pct) || pct < 0) return trayBatteryUnknown;
  return trayBatteryByStep[Math.min(5, Math.max(0, Math.round(pct / 20)))];
}

function pad2(n: number) {
  return String(n).padStart(2, "0");
}
function historyFullTime(t: number) {
  const d = new Date(t * 1000);
  if (Number.isNaN(d.getTime())) return "—";
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}
function historyAxisTime(t: number, range: string, index?: number) {
  const d = new Date(t * 1000);
  if (Number.isNaN(d.getTime())) return "";
  const hm = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  if (range === "24h" && index !== 0 && index !== 4) return hm;
  return `${d.getMonth() + 1}/${d.getDate()} ${hm}`;
}

type AccentPalette = { border: string; solid: string; text: string };
const ACCENT_PRESETS: Record<string, AccentPalette> = {
  green: { border: "#3fa86a", solid: "#2a7a4b", text: "#e6e8ec" },
  blue: { border: "#4da3e0", solid: "#1f6b9a", text: "#e6e8ec" },
  orange: { border: "#f0a04b", solid: "#8a4b0c", text: "#e6e8ec" },
  purple: { border: "#a78bfa", solid: "#5b3ea8", text: "#e6e8ec" },
};
const TASKBAR_NUMBER_DEFAULTS: Record<string, number> = {
  item_gap: 6,
  device_gap: 8,
  row_gap: 0,
  pad_left: 8,
  pad_right: 8,
  pad_top: 0,
  pad_bottom: 0,
  anchor_gap: 8,
  offset_x: 0,
  max_devices: 4,
  per_line: 2,
  font_pt: 9,
  font_px: 12,
  stale_grace_secs: 300,
  low_battery_threshold: 20,
};
function luminanceOfHex(hex: string): number {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex);
  if (!m) return 0;
  const c = [0, 2, 4].map((i) => {
    const x = parseInt(m[1].slice(i, i + 2), 16) / 255;
    return x <= 0.03928 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4);
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}
function accentPalette(accent: string): AccentPalette {
  const name = String(accent || "green").toLowerCase();
  if (ACCENT_PRESETS[name]) return ACCENT_PRESETS[name];
  const m = /^#([0-9a-f]{6})$/i.exec(name);
  if (!m) return ACCENT_PRESETS.green;
  const border = "#" + m[1].toUpperCase();
  const solid =
    "#" +
    [0, 2, 4]
      .map((i) => Math.round(parseInt(m[1].slice(i, i + 2), 16) * 0.42).toString(16).padStart(2, "0"))
      .join("");
  return { border, solid, text: luminanceOfHex(solid) > 0.38 ? "#14161a" : "#e6e8ec" };
}
function rgbaOfHex(hex: string, alpha: number): string {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex);
  if (!m) return "rgba(63, 168, 106, " + alpha + ")";
  const r = parseInt(m[1].slice(0, 2), 16);
  const g = parseInt(m[1].slice(2, 4), 16);
  const b = parseInt(m[1].slice(4, 6), 16);
  return "rgba(" + r + ", " + g + ", " + b + ", " + alpha + ")";
}
function packSourceLabel(source: string): string {
  const s = String(source || "unknown");
  if (s === "github") return "官方源";
  if (s === "zip") return "本地 ZIP（第三方来源）";
  return "来源未记录（旧版或手动放置）";
}
function packTrustLabel(p: any): string {
  if (!p) return "";
  if (p.source === "github" || p.trustMode === "official") return "官方源，已信任";
  if (p.trustMode === "always") return "已信任（开发模式：始终信任该设备包 ID）";
  if (p.trustMode === "version" || p.trusted) return "已信任（内容变化后需重新确认）";
  return "未信任（选择前会弹出确认）";
}
function injectDeviceTheme(html: string, accent: string): string {
  if (!html) return html;
  const palette = accentPalette(accent);
  const css =
    ":root{" +
    "--xh-accent:" + palette.border + ";" +
    "--xh-accent-soft:" + rgbaOfHex(palette.border, 0.16) + ";" +
    "--xh-on-accent:" + palette.text + ";" +
    "--xh-theme:" + accent + ";" +
    "}";
  const styleTag = '<style id="xh-theme-vars">' + css + "</style>";
  const idx = html.toLowerCase().lastIndexOf("</head>");
  return idx >= 0 ? html.slice(0, idx) + styleTag + html.slice(idx) : styleTag + html;
}
// 设备包现有 HTML 界面仍调用 window.__TAURI__.core.invoke(cmd,args)；
// 这里把同一组 dev_* 能力级命令桥到 NSH host，不改设备包 HTML/JS。
const WEB_SHIM = `(function () {
  var deviceSession = "__DEVICE_SESSION__";
  // Device HTML is configuration UI, not a document reader: suppress the
  // WebView2 default context menu (Back/Reload/Save/Inspect/etc.) globally.
  try {
    document.addEventListener("contextmenu", function (ev) {
      ev.preventDefault();
      return false;
    }, true);
  } catch (e) {}
  var pending = new Map();
  var seq = 0;
  function invoke(cmd, args) {
    return new Promise(function (resolve, reject) {
      var id = ++seq;
      pending.set(id, { resolve: resolve, reject: reject });
      window.nsh.postMessage(JSON.stringify({ id: id, cmd: cmd, args: args || {}, session: deviceSession }));
    });
  }
  window.__TAURI__ = { core: { invoke: invoke } };
  // Host -> device page connection events. device packs may either use
  // window.nshConnection.onChange(fn) or listen to window "message" events
  // with { type: "connection", connection: { state, bus, product, configurable } }.
  var connectionListeners = [];
  var connectionState = null;
  function emitConnection(c) {
    connectionState = c || null;
    for (var i = 0; i < connectionListeners.length; i++) {
      try { connectionListeners[i](connectionState); } catch (e) {}
    }
  }
  window.nshConnection = {
    get current() { return connectionState; },
    onChange: function (fn) {
      if (typeof fn !== "function") return function () {};
      connectionListeners.push(fn);
      if (connectionState) { try { fn(connectionState); } catch (e) {} }
      return function () {
        var idx = connectionListeners.indexOf(fn);
        if (idx >= 0) connectionListeners.splice(idx, 1);
      };
    },
  };
  window.addEventListener("message", function (ev) {
    var msg;
    try { msg = JSON.parse(ev.data); } catch (e) { return; }
    if (msg && msg.type === "connection") { emitConnection(msg.connection); return; }
    if (!msg || msg.id === undefined || !pending.has(msg.id)) return;
    var p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.ok) p.resolve(msg.value); else p.reject(new Error(msg.error || "host error"));
  });
  // 设备页运行期 fetch 相对路径时，经 host 读取设备包 ui/ 内的本地资源。
  function isLocalUrl(url) {
    return !!url && !/^(?:[a-z][a-z0-9+.-]*:|\\/\\/|#)/i.test(url);
  }
  function decodeAsset(r) {
    var bin = atob(r.base64 || "");
    var arr = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
    return arr;
  }
  var nativeFetch = typeof fetch === "function" ? fetch.bind(window) : null;
  window.fetch = function (input, init) {
    var url = typeof input === "string" ? input : (input && input.url) || "";
    if (!isLocalUrl(url) || !nativeFetch) {
      if (!nativeFetch) return Promise.reject(new Error("fetch unavailable"));
      return nativeFetch(input, init);
    }
    return invoke("asset_read", { path: url }).then(function (r) {
      return new Response(decodeAsset(r), {
        status: 200,
        headers: { "Content-Type": r.mime || "application/octet-stream" },
      });
    });
  };
  // 动态 new Image().src = "相对路径"：同样经 asset.read 转成 blob URL。
  try {
    var imgDesc = Object.getOwnPropertyDescriptor(HTMLImageElement.prototype, "src");
    if (imgDesc && imgDesc.set) {
      Object.defineProperty(HTMLImageElement.prototype, "src", {
        get: function () { return imgDesc.get.call(this); },
        set: function (val) {
          var self = this;
          var raw = String(val);
          if (!isLocalUrl(raw)) { imgDesc.set.call(self, raw); return; }
          invoke("asset_read", { path: raw }).then(function (r) {
            var blob = new Blob([decodeAsset(r)], { type: r.mime || "application/octet-stream" });
            imgDesc.set.call(self, URL.createObjectURL(blob));
          }).catch(function () { imgDesc.set.call(self, raw); });
        },
      });
    }
  } catch (e) {}
})();`;

function deviceShimFor(session: string) {
  return WEB_SHIM.replace("__DEVICE_SESSION__", session || "");
}

// 悬浮窗（per-pack AppView 与 CHDL overlay）的形态、内容和交互尚未完成产品设计：
// 先整体隐藏入口并停止自动创建，代码保留以便后续定稿后重新启用。
const OVERLAYS_ENABLED = false;

function App() {
  const packs = signal<any[]>([]);
  const selected = signal("");
  const caps = signal<any[]>([]);
  const listenVals = signal<Record<string, number>>({});
  const status = signal("正在加载设备包…");
  const busy = signal(false);

  const view = signal("devices");
  const settings = signal<any>(null);
  const settingsPath = signal("");
  const settingsMsg = signal("");
  const settingsScan = signal<string[]>([]);
  const settingsChanged = signal(false);
  const restarting = signal(false);
  const packManager = signal<any>(null);
  const packManagerMsg = signal("");
  const packManagerBusy = signal(false);
  const trustPrompt = signal<any>(null);
  const trustAlways = signal(false);
  const preparedZip = signal<any>(null);
  const zipTrustAlways = signal(false);
  const zipTrustBusy = signal(false);
  const taskbarConfig = signal<any>(null);
  const taskbarMsg = signal("");
  const taskbarBgInput = signal("");
  const taskbarNumberDrafts = signal<Record<string, string>>({});
  const taskbarDirty = signal(false);
  const taskbarSaving = signal(false);
  const taskbarHelp = signal("");
  const toggleTaskbarHelp = (key: string) => taskbarHelp.set(taskbarHelp() === key ? "" : key);
  const taskbarColorOpen = signal(false);
  const taskbarMonitors = signal<any[]>([]);
  const historyRange = signal("24h");
  const historyData = signal<any>(null);
  const historyError = signal("");
  const historyLoading = signal(false);
  const historyHover = signal<number | null>(null);
  let historyReqSeq = 0;
  const unsavedPrompt = signal(false);
  const fontPickerOpen = signal(false);
  const fontQuery = signal("");
  const installedFonts = signal<string[]>([]);
  const fontsLoading = signal(false);
  const fontsMsg = signal("");
  const iconEditorPack = signal("");
  const iconEditorDevice = () => packs().find((p: any) => p.id === iconEditorPack());
  const taskbarFontUnit = () => (taskbarConfig()?.font_unit === "px" ? "px" : "pt");
  const iconPreviews = signal<Record<string, string>>({});
  const iconChoices = signal<Record<string, string>>({});
  let iconPreviewSeq = 0;
  const sidebarWidth = signal(280);
  let sidebarSaveTimer: any = null;
  const themeAccent = signal("green");
  const themeCustom = signal("");
  const themeMsg = signal("");
  const theme = () => accentPalette(themeAccent());
  const accent = () => theme().border;
  const accentSolid = () => theme().solid;
  const accentText = () => theme().text;
  const clickThrough = signal(false);
  const layoutBounds = signal<any[]>([]);
  const layoutMsg = signal("");
  const overlayCatalog = signal<any[]>([]);
  const overlayLayout = signal<any>(null);
  const overlayMsg = signal("");
  let overlaySeq = 0;
  const deviceHtml = signal("");
  const deviceOrigin = signal("");
  const deviceBaseUrl = signal("");
  const devicePackage = signal("");
  const deviceSession = signal("");
  const deviceShim = signal(deviceShimFor(""));
  const deviceConnection = signal<any>(null);
  let lastConnectionKey = "";
  let webRef: any = null;

  const selectedPack = () => packs().find((p: any) => p.id === selected());

  Application.setQuitMode("explicit");
  // 官方风格：主窗口由根组件里的 <Window id="main"> 声明；App 在其内部渲染，因此 currentWindow() 就是它。
  const win = currentWindow();
  win.on("closePress", () => win.hide());
  function showMainWindow() {
    win.show();
    win.focus();
  }
  let trayRefreshSeq = 0;
  async function refreshTray() {
    const seq = ++trayRefreshSeq;
    try {
      const plan: any = await host.call("tray.plan");
      if (seq !== trayRefreshSeq) return;
      Tray.set({
        icon: trayBatteryIcon(Number(plan.battery ?? -1)),
        tooltip: plan.tooltip || "CrossHid NSH 原型",
        onClick: showMainWindow,
        menu: [
          { label: "显示主窗口", onSelect: showMainWindow },
          { label: "隐藏到托盘", onSelect: () => win.hide() },
          ...(OVERLAYS_ENABLED
            ? [
                { label: "显示 / 隐藏悬浮窗", onSelect: () => toggleAppviews() },
                { label: "切换悬浮窗点击穿透", onSelect: () => toggleClickThrough() },
              ]
            : []),
          { type: "separator" },
          {
            label: "设置…",
            onSelect: () => {
              showMainWindow();
              openSettings();
            },
          },
          {
            label: "打开数据目录",
            onSelect: () => {
              host.call("settings.openDir", {}).catch(() => {});
            },
          },
          { type: "separator" },
          { role: "quit" },
        ],
      });
    } catch (_) {
      // 保留静态兜底菜单
    }
  }
  function setupTray() {
    Tray.set({
      icon: trayBatteryUnknown,
      tooltip: "CrossHid NSH 原型",
      onClick: showMainWindow,
      menu: [
        { label: "显示主窗口", onSelect: showMainWindow },
        { label: "隐藏到托盘", onSelect: () => win.hide() },
        ...(OVERLAYS_ENABLED
          ? [
              { label: "显示 / 隐藏悬浮窗", onSelect: () => toggleAppviews() },
              { label: "切换悬浮窗点击穿透", onSelect: () => toggleClickThrough() },
            ]
          : []),
        { type: "separator" },
        { role: "quit" },
      ],
    });
  }
  effect(() => {
    setupTray();
  });
  Application.on("secondInstance", () => {
    win.show();
    win.focus();
  });

  const capValue = (cap: any): number | null => {
    if (cap.kind === "listen") {
      const live = listenVals()[cap.key];
      return live === undefined ? cap.value : live;
    }
    return cap.value;
  };

  const stepOf = (cap: any): number => {
    if (cap.min === null || cap.max === null) return 1;
    return Math.max(1, Math.round((cap.max - cap.min) / 20));
  };

  async function reloadCaps(packId: string) {
    try {
      const next: any = await host.call("caps.get", { pack: packId });
      if (selected() === packId) caps.set(next);
    } catch (e: any) {
      status.set("读取能力失败: " + (e.message || e));
    }
  }

  async function loadPackHtml(packId: string) {
    deviceHtml.set("");
    deviceOrigin.set("");
    deviceBaseUrl.set("");
    devicePackage.set("");
    deviceSession.set("");
    deviceShim.set(deviceShimFor(""));
    deviceConnection.set(null);
    lastConnectionKey = "";
    const p = packs().find((x: any) => x.id === packId);
    if (!p || !p.hasUi || p.uiMode === "generic") return;
    try {
      const r: any = await host.call("pack.html", { pack: packId });
      if (selected() === packId) {
        devicePackage.set(packId);
        deviceSession.set(r.session || "");
        deviceShim.set(deviceShimFor(r.session || ""));
        deviceOrigin.set(r.origin || "");
        deviceBaseUrl.set(r.baseUrl || "");
        deviceHtml.set(r.html || "");
      }
    } catch (e: any) {
      status.set("加载设备界面失败: " + (e.message || e));
    }
  }

  async function onWebMessage(raw: any) {
    let req: any;
    try {
      req = JSON.parse(raw);
    } catch (_) {
      return;
    }
    if (!req || req.id === undefined) return;
    const session = deviceSession();
    const pack = devicePackage();
    // The page must prove it belongs to the currently active device session.
    // Old pages (or forged/stale postMessage calls) are dropped here and again
    // by the Rust host's token → pack binding.
    if (!session || !pack || req.session !== session) return;
    const args = req.args || {};
    let ok = true;
    let value: any = null;
    let error: any = "";
    try {
      switch (req.cmd) {
        case "dev_caps":
          value = await host.call("caps.get", { pack: pack, session: session });
          break;
        case "dev_info":
          value = await host.call("dev.info", { pack: pack, session: session });
          break;
        case "dev_listen":
          value = await host.call("listen.values", { pack: pack, session: session });
          break;
        case "dev_get":
          value = await host.call("dev.get", { pack: pack, cap: args.cap, session: session });
          break;
        case "dev_set":
          value = await host.call("dev.set", {
            pack: pack,
            cap: args.cap,
            value: args.value,
            session: session,
          });
          break;
        case "dev_action":
          value = await host.call("dev.action", {
            pack: pack,
            cap: args.cap,
            vars: args.vars || {},
            session: session,
          });
          break;
        case "dev_reset":
          value = await host.call("dev.reset", {
            pack: pack,
            slot: args.slot,
            session: session,
          });
          break;
        case "asset_read":
          value = await host.call("asset.read", {
            pack: pack,
            path: args.path,
            session: session,
          });
          break;
        default:
          throw new Error("unsupported device command: " + req.cmd);
      }
    } catch (e: any) {
      ok = false;
      error = e && e.message ? e.message : String(e);
    }
    if (deviceSession() === session && webRef) {
      webRef.postMessage(JSON.stringify({ id: req.id, ok: ok, value: value, error: error }));
    }
  }

  async function selectPack(id: string) {
    if (busy()) return;
    const target = packs().find((x: any) => x.id === id);
    if (target && target.source !== "github" && !target.trusted) {
      trustAlways.set(false);
      trustPrompt.set(target);
      return;
    }
    view.set("devices");
    selected.set(id);
    caps.set([]);
    listenVals.set({});
    deviceHtml.set("");
    deviceOrigin.set("");
    deviceBaseUrl.set("");
    devicePackage.set("");
    deviceSession.set("");
    deviceShim.set(deviceShimFor(""));
    deviceConnection.set(null);
    lastConnectionKey = "";
    status.set("正在读取 " + id + " …");
    await reloadCaps(id);
    await loadPackHtml(id);
    const p = packs().find((x: any) => x.id === id);
    if (p && !p.supportedHere) {
      status.set(p.unsupportedReason || "当前系统不支持该设备包");
    } else if (selected() === id) {
      // Successful device load needs no debug-style footer line; keep the
      // footer clear for action results and errors.
      status.set("");
    }
  }

  async function applyChoice(cap: any, value: number) {
    if (busy() || !selected()) return;
    busy.set(true);
    try {
      if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame) {
        const vars: any = {};
        vars[cap.param || "value"] = value;
        await host.call("cap.action", { pack: selected(), cap: cap.key, vars });
      } else {
        await host.call("cap.set", { pack: selected(), cap: cap.key, value });
      }
      await reloadCaps(selected());
      status.set(cap.name + " 已更新");
    } catch (e: any) {
      status.set(cap.name + " 失败: " + (e.message || e));
    } finally {
      busy.set(false);
    }
  }

  async function applyNumber(cap: any, value: number) {
    if (busy() || !selected()) return;
    if (cap.min !== null && value < cap.min) value = cap.min;
    if (cap.max !== null && value > cap.max) value = cap.max;
    busy.set(true);
    try {
      if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame && cap.param) {
        const vars: any = {};
        vars[cap.param] = value;
        await host.call("cap.action", { pack: selected(), cap: cap.key, vars });
      } else {
        await host.call("cap.set", { pack: selected(), cap: cap.key, value });
      }
      await reloadCaps(selected());
      status.set(cap.name + " → " + value);
    } catch (e: any) {
      status.set(cap.name + " 失败: " + (e.message || e));
    } finally {
      busy.set(false);
    }
  }

  async function applyAction(cap: any) {
    if (busy() || !selected()) return;
    busy.set(true);
    try {
      await host.call("cap.action", { pack: selected(), cap: cap.key, vars: {} });
      await reloadCaps(selected());
      status.set(cap.name + " 已执行");
    } catch (e: any) {
      status.set(cap.name + " 失败: " + (e.message || e));
    } finally {
      busy.set(false);
    }
  }

  async function refreshIconPreviews() {
    const seq = ++iconPreviewSeq;
    const list = packs();
    const out: Record<string, string> = {};
    await Promise.all(
      list.map(async (p: any) => {
        try {
          const r: any = await host.call("taskbar.iconPreview", { pack: p.id });
          if (r && r.dataUrl) out[p.id] = r.dataUrl;
        } catch (_) {
          // A preview failure must not affect the device list.
        }
      }),
    );
    if (seq === iconPreviewSeq) iconPreviews.set(out);
  }

  async function init() {
    try {
      try {
        const savedTheme: any = await host.call("theme.get");
        if (savedTheme && savedTheme.accent) {
          themeAccent.set(savedTheme.accent);
          if (String(savedTheme.accent).startsWith("#")) themeCustom.set(savedTheme.accent);
        }
        if (savedTheme && Number.isFinite(Number(savedTheme.sidebar_width))) {
          sidebarWidth.set(Math.min(480, Math.max(220, Math.round(Number(savedTheme.sidebar_width)))));
        }
      } catch (_) {
        // 主题读取失败时使用默认绿色
      }
      try {
        // The device card's ⋮ editor can be opened without ever visiting
        // Settings, so taskbar config must be loaded at startup.
        const tc: any = await host.call("taskbar.get");
        taskbarConfig.set(tc);
        taskbarNumberDrafts.set({});
        if (tc && typeof tc.background === "string" && tc.background.startsWith("#")) {
          taskbarBgInput.set(tc.background);
        } else {
          taskbarBgInput.set("");
        }
      } catch (_) {
        // 任务栏读取失败不阻塞设备列表
      }
      const list: any = await host.call("packs.list");
      packs.set(list);
      await refreshIconPreviews();
      await loadPackManager();
      const first = list.find((p: any) => p.supportedHere) || list[0];
      if (first) {
        await selectPack(first.id);
      } else {
        status.set("尚未安装设备包。请在右侧安装官方设备包或导入 ZIP。");
      }
      if (OVERLAYS_ENABLED) {
        try {
          await host.call("appview.start");
        } catch (e: any) {
          status.set("启动每包 AppView 失败: " + (e.message || e));
        }
      }

    } catch (e: any) {
      status.set("加载设备包失败: " + (e.message || e));
    }
  }

  async function pollListen() {
    const id = selected();
    if (!id) return;
    try {
      const v: any = await host.call("listen.values", { pack: id });
      if (selected() === id) listenVals.set(v);
    } catch (_) {
      // 轮询失败不打断用户
    }
    if (
      view() === "devices" &&
      selectedPack() &&
      selectedPack().hasUi &&
      selectedPack().uiMode !== "generic"
    ) {
      void refreshDeviceConnection(false);
    }
  }

  /// Push the host's HID probe result to the active device WebView whenever
  /// it changes (and once on page load). The polled dev.info call is also the
  /// fallback for packs that only ask on their own initialisation.
  async function refreshDeviceConnection(force: boolean) {
    const pack = devicePackage();
    const session = deviceSession();
    if (!pack || !session || !webRef || view() !== "devices") return;
    try {
      const info: any = await host.call("dev.info", { pack, session });
      if (devicePackage() !== pack || deviceSession() !== session || view() !== "devices") return;
      const connection = info && info.connection ? info.connection : null;
      const key = JSON.stringify(connection);
      if (!force && key === lastConnectionKey) return;
      lastConnectionKey = key;
      deviceConnection.set(connection);
      webRef.postMessage(JSON.stringify({ type: "connection", connection }));
    } catch (_) {
      // Probe may fail transiently during unplug/replug; keep the last state.
    }
  }

  async function toggleAppviews() {
    try {
      const r: any = await host.call("appview.toggle");
      status.set(r.visible ? "AppView 悬浮窗已显示" : "AppView 悬浮窗已隐藏");
    } catch (e: any) {
      status.set("切换 AppView 失败: " + (e.message || e));
    }
  }

  async function resetAppviews() {
    try {
      await host.call("appview.resetPositions");
      status.set("AppView 悬浮窗位置已重置");
      if (view() === "layout") refreshBounds();
    } catch (e: any) {
      status.set("重置 AppView 位置失败: " + (e.message || e));
    }
  }

  async function refreshBounds() {
    try {
      const r: any = await host.call("appview.bounds");
      layoutBounds.set(r.windows || []);
    } catch (e: any) {
      layoutMsg.set("读取布局失败: " + (e.message || e));
    }
  }

  async function openLayout() {
    layoutMsg.set("");
    await refreshBounds();
    view.set("layout");
  }

  function editBound(pack: string, field: string, value: string) {
    layoutBounds.set(
      layoutBounds().map((b: any) => (b.pack === pack ? { ...b, [field]: value } : b)),
    );
  }

  async function applyBound(b: any) {
    try {
      await host.call("appview.setBounds", {
        pack: b.pack,
        x: Number(b.x),
        y: Number(b.y),
        w: Number(b.w),
        h: Number(b.h),
      });
      layoutMsg.set("已应用: " + b.name);
      await refreshBounds();
    } catch (e: any) {
      layoutMsg.set("失败: " + (e.message || e));
    }
  }

  async function openOverlayEditor() {
    try {
      const cat: any = await host.call("overlay.catalog");
      const layout: any = await host.call("overlay.get");
      if (!layout.window) {
        layout.window = { x: 0, y: 0, width: 420, height: 160, topmost: true, interactive: true, opacity: 1 };
      }
      overlayCatalog.set(cat || []);
      overlayLayout.set(layout);
      overlaySeq = (layout.regions || []).length;
      overlayMsg.set("");
      view.set("overlay");
    } catch (e: any) {
      status.set("打开 overlay 编辑器失败: " + (e.message || e));
    }
  }

  function overlayWindow(field: string, value: any) {
    const l = overlayLayout();
    if (!l) return;
    overlayLayout.set({ ...l, window: { ...l.window, [field]: value } });
  }

  function overlayAddRegion(spec: any) {
    const l = overlayLayout();
    if (!l) return;
    const W = Number(l.window.width) || 420;
    const H = Number(l.window.height) || 160;
    const w = spec.size ? spec.size[0] : 180;
    const h = spec.size ? spec.size[1] : 80;
    const n = (l.regions || []).length;
    const regions = [
      ...(l.regions || []),
      {
        id: "r" + ++overlaySeq,
        pack: spec.pack,
        region: spec.region,
        rect: [Math.min(8 + n * 8, Math.max(0, W - w)), Math.min(8 + n * 8, Math.max(0, H - h)), w, h],
      },
    ];
    overlayLayout.set({ ...l, regions });
  }

  function overlayEditRect(id: string, index: number, value: string) {
    const l = overlayLayout();
    if (!l) return;
    const n = Number(value);
    const regions = (l.regions || []).map((r: any) =>
      r.id === id
        ? { ...r, rect: r.rect.map((x: number, i: number) => (i === index ? (Number.isFinite(n) ? n : 0) : x)) }
        : r,
    );
    overlayLayout.set({ ...l, regions });
  }

  function overlayRemoveRegion(id: string) {
    const l = overlayLayout();
    if (!l) return;
    overlayLayout.set({ ...l, regions: (l.regions || []).filter((r: any) => r.id !== id) });
  }

  function overlayRegionName(inst: any) {
    const s = overlayCatalog().find((c: any) => c.pack === inst.pack && c.region === inst.region);
    return s ? s.name : inst.pack + "::" + inst.region;
  }

  async function saveOverlayLayout() {
    const l = overlayLayout();
    if (!l) return;
    try {
      await host.call("overlay.save", { layout: l });
      overlayMsg.set("已保存 overlay.toml");
    } catch (e: any) {
      overlayMsg.set("保存失败: " + (e.message || e));
    }
  }

  async function toggleChdlOverlay() {
    try {
      const r: any = await host.call("overlay.toggle");
      status.set(r.visible ? "CHDL overlay 已显示" : "CHDL overlay 已隐藏");
    } catch (e: any) {
      status.set("切换 CHDL overlay 失败: " + (e.message || e));
    }
  }

  async function toggleClickThrough() {
    try {
      const r: any = await host.call("appview.clickThrough.toggle");
      clickThrough.set(!!r.clickThrough);
      status.set(r.clickThrough ? "AppView 已整窗点击穿透" : "AppView 恢复可点击");
    } catch (e: any) {
      status.set("切换点击穿透失败: " + (e.message || e));
    }
  }

  async function openSettings() {
    if (view() === "settings" && taskbarDirty()) {
      unsavedPrompt.set(true);
      return;
    }
    try {
      const s: any = await host.call("settings.get");
      settings.set(s);
      settingsPath.set(s.dataDir);
      settingsMsg.set("");
      settingsScan.set([]);
      settingsChanged.set(false);
      packManagerMsg.set("");
      await loadPackManager();
      taskbarMsg.set("");
      taskbarDirty.set(false);
      taskbarSaving.set(false);
      try {
        const tc: any = await host.call("taskbar.get");
        taskbarConfig.set(tc);
        taskbarNumberDrafts.set({});
        if (tc && typeof tc.background === "string" && tc.background.startsWith("#")) {
          taskbarBgInput.set(tc.background);
        } else {
          taskbarBgInput.set("");
        }
      } catch (_) {
        taskbarConfig.set(null);
        taskbarNumberDrafts.set({});
      }
      await refreshTaskbarMonitors();
      view.set("settings");
    } catch (e: any) {
      status.set("读取设置失败: " + (e.message || e));
    }
  }

  async function applySettings(reset: boolean) {
    if (restarting()) return;
    try {
      const r: any = reset
        ? await host.call("settings.reset")
        : await host.call("settings.apply", { path: settingsPath() });
      settingsChanged.set(!!r.changed);
      settingsMsg.set(r.changed ? "已保存；需要重启才能重新加载设备包与监听线程。" : "已保存（目录未变化）");
      const s: any = await host.call("settings.get");
      settings.set(s);
      settingsPath.set(s.dataDir);
    } catch (e: any) {
      settingsMsg.set("失败: " + (e.message || e));
    }
  }

  let taskbarPollBusy = false;
  async function pollTaskbarSelect() {
    if (taskbarPollBusy) return;
    taskbarPollBusy = true;
    try {
      const r: any = await host.call("taskbar.takeSelect");
      if (r && r.pack) {
        showMainWindow();
        await selectPack(r.pack);
      }
    } catch (_) {
      // taskbar select polling must never break the UI
    } finally {
      taskbarPollBusy = false;
    }
  }
  effect(() => {
    setInterval(pollTaskbarSelect, 500);
  });

  let taskbarSaveTimer: any = null;
  let taskbarSaveSeq = 0;
  let taskbarSavePending = false;
  function taskbarField(field: string, value: any) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    taskbarConfig.set({ ...cfg, [field]: value });
    taskbarDirty.set(true);
    taskbarMsg.set("有未保存的修改，点击「保存任务栏设置」后生效");
  }

  function taskbarSelectedMonitors(cfg: any): string[] {
    const list = Array.isArray(cfg?.monitors)
      ? cfg.monitors.filter((x: any) => typeof x === "string" && x.trim())
      : [];
    if (list.length) return list;
    return [cfg?.monitor || "primary"];
  }

  function taskbarMonitorActive(id: string): boolean {
    const cfg = taskbarConfig();
    if (!cfg) return id === "primary";
    return taskbarSelectedMonitors(cfg).some((x) => x.toLowerCase() === id.toLowerCase());
  }

  function toggleTaskbarMonitor(id: string) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    const cur = taskbarSelectedMonitors(cfg);
    const exists = cur.some((x) => x.toLowerCase() === id.toLowerCase());
    const next = exists
      ? cur.filter((x) => x.toLowerCase() !== id.toLowerCase())
      : [...cur, id];
    if (!next.length) return;
    taskbarField("monitors", next);
    taskbarField("monitor", next[0]);
  }

  function monitorOverrideFor(id: string): any {
    const ovs = taskbarConfig()?.monitor_overrides || {};
    const key = Object.keys(ovs).find((k) => k.toLowerCase() === id.toLowerCase());
    const raw = key ? ovs[key] || {} : {};
    const out: any = {};
    for (const k of Object.keys(raw)) {
      if (raw[k] !== null && raw[k] !== undefined) out[k] = raw[k];
    }
    return out;
  }

  function setMonitorOverride(id: string, field: string, value: any) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    const ovs = { ...(cfg.monitor_overrides || {}) };
    const key = Object.keys(ovs).find((k) => k.toLowerCase() === id.toLowerCase()) || id;
    const raw = ovs[key] || {};
    const ov: any = {};
    for (const k of Object.keys(raw)) {
      if (raw[k] !== null && raw[k] !== undefined) ov[k] = raw[k];
    }
    if (value === undefined || value === null || value === "") delete ov[field];
    else ov[field] = value;
    if (Object.keys(ov).length) ovs[key] = ov;
    else delete ovs[key];
    taskbarField("monitor_overrides", ovs);
  }

  async function refreshTaskbarMonitors() {
    try {
      const m: any = await host.call("taskbar.monitors");
      taskbarMonitors.set(Array.isArray(m?.monitors) ? m.monitors : []);
    } catch (_) {
      taskbarMonitors.set([]);
    }
  }

  function taskbarAnchorLabel(value: string, orientation?: string): string {
    if (value === "tray-left") return orientation === "vertical" ? "托盘旁" : "托盘左侧";
    if (value === "taskbar-left") return orientation === "vertical" ? "任务栏上端" : "任务栏左端";
    return orientation === "vertical" ? "任务栏下端" : "任务栏右端";
  }

  function taskbarNumberDraftValue(field: string) {
    const drafts = taskbarNumberDrafts();
    if (Object.prototype.hasOwnProperty.call(drafts, field)) return drafts[field];
    const cfg = taskbarConfig();
    if (!cfg) return "";
    if (field === "font_px") return String(cfg.font_px ?? 12);
    if (field === "font_pt") return String(cfg.font_pt ?? 9);
    return String(cfg[field] ?? "");
  }

  function setTaskbarNumberDraft(field: string, raw: any) {
    taskbarNumberDrafts.set({ ...taskbarNumberDrafts(), [field]: String(raw ?? "") });
  }

  function commitTaskbarNumberDraft(field: string) {
    const drafts = taskbarNumberDrafts();
    if (!Object.prototype.hasOwnProperty.call(drafts, field)) return;
    const raw = String(drafts[field] ?? "").trim();
    const next = { ...drafts };
    delete next[field];
    taskbarNumberDrafts.set(next);
    const n = Number(raw);
    if (raw !== "" && Number.isFinite(n)) {
      taskbarField(field, Math.trunc(n));
    } else {
      taskbarMsg.set("请输入有效数字");
    }
  }

  function resetTaskbarNumberField(field: string) {
    const def = TASKBAR_NUMBER_DEFAULTS[field];
    if (def === undefined) return;
    const next = { ...taskbarNumberDrafts() };
    delete next[field];
    taskbarNumberDrafts.set(next);
    taskbarField(field, def);
  }

  function resetTaskbarSpacingDefaults() {
    const fields = [
      "item_gap",
      "device_gap",
      "row_gap",
      "pad_left",
      "pad_right",
      "pad_top",
      "pad_bottom",
      "anchor_gap",
    ];
    const next = { ...taskbarNumberDrafts() };
    for (const field of fields) delete next[field];
    taskbarNumberDrafts.set(next);
    const cfg = taskbarConfig();
    if (!cfg) return;
    const patch: Record<string, number> = {};
    for (const field of fields) patch[field] = TASKBAR_NUMBER_DEFAULTS[field];
    taskbarConfig.set({ ...cfg, ...patch });
    taskbarDirty.set(true);
    taskbarMsg.set("已恢复内容排版与间距默认值");
  }

  function taskbarNumberResetButton(field: string) {
    const def = TASKBAR_NUMBER_DEFAULTS[field];
    if (def === undefined) return null;
    const current = taskbarNumberDraftValue(field).trim();
    if (current !== "" && Number(current) === def) return null;
    return (
      <View
        class="rounded-md border px-1.5 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
        style={{ borderColor: "#3a414c" }}
        onPress={() => resetTaskbarNumberField(field)}
      >
        <Text class="text-xs" style={{ color: "#8b93a1" }}>↺</Text>
      </View>
    );
  }

  function applyTaskbarBgInput() {
    const raw = String(taskbarBgInput() || "").trim();
    if (!/^#[0-9A-Fa-f]{6}$/.test(raw)) {
      taskbarMsg.set("背景色必须是 #RRGGBB");
      return;
    }
    taskbarField("background", raw.toUpperCase());
  }

  function normalizeHexColor(raw: any) {
    let s = String(raw ?? "").trim();
    if (/^[0-9a-fA-F]{6}$/.test(s)) s = "#" + s;
    return /^#[0-9a-fA-F]{6}$/.test(s) ? s.toUpperCase() : "";
  }

  function taskbarPickerColor() {
    return taskbarCustomColor() || "#3A414C";
  }

  function taskbarCustomColor() {
    return normalizeHexColor(taskbarBgInput())
      || normalizeHexColor(taskbarConfig()?.background)
      || "";
  }

  function applyTaskbarPick(event: any) {
    const hex = normalizeHexColor(event?.formatted) || normalizeHexColor(event?.value);
    if (!hex) return;
    taskbarBgInput.set(hex);
    taskbarField("background", hex);
  }

  async function saveTaskbarConfig() {
    const cfg = taskbarConfig();
    if (!cfg) return;
    if (taskbarSaving()) {
      // An auto-save request can arrive while the previous request is in
      // flight (especially while typing a device name). Don't drop it: run
      // one more save with the latest draft as soon as this request finishes.
      taskbarSavePending = true;
      return;
    }
    const seq = ++taskbarSaveSeq;
    taskbarSaving.set(true);
    try {
      const saved: any = await host.call("taskbar.save", { config: cfg });
      if (seq === taskbarSaveSeq) {
        taskbarConfig.set(saved);
        taskbarNumberDrafts.set({});
        taskbarDirty.set(false);
        taskbarMsg.set("任务栏设置已保存");
        await refreshIconPreviews();
        void refreshTray();
      }
    } catch (e: any) {
      if (seq === taskbarSaveSeq) taskbarMsg.set("保存失败: " + (e.message || e));
    } finally {
      // This request owns the in-flight flag, even when a newer keystroke made
      // its response stale. Always release it, then flush the pending draft.
      taskbarSaving.set(false);
      if (taskbarSavePending) {
        taskbarSavePending = false;
        void saveTaskbarConfig();
      }
    }
  }

  async function openTaskbarLog() {
    try {
      await host.call("taskbar.openLog");
      taskbarMsg.set("已打开任务栏日志");
    } catch (e: any) {
      taskbarMsg.set("打开任务栏日志失败: " + (e.message || e));
    }
  }

  async function openTaskbarDiagnostics() {
    try {
      const r: any = await host.call("taskbar.diagnostics");
      taskbarMsg.set(r?.opened ? "诊断报告已生成并打开: " + (r?.path || "") : "诊断报告已生成: " + (r?.path || ""));
    } catch (e: any) {
      taskbarMsg.set("生成诊断报告失败: " + (e.message || e));
    }
  }

  async function loadInstalledFonts() {
    if (fontsLoading()) return;
    fontsLoading.set(true);
    fontsMsg.set("");
    try {
      const r: any = await host.call("taskbar.fonts");
      installedFonts.set(Array.isArray(r?.fonts) ? r.fonts : []);
    } catch (e: any) {
      fontsMsg.set("读取已安装字体失败: " + (e.message || e));
    } finally {
      fontsLoading.set(false);
    }
  }

  function openFontPicker() {
    fontQuery.set("");
    fontPickerOpen.set(true);
    void loadInstalledFonts();
  }

  function filteredFonts() {
    const q = fontQuery().trim().toLowerCase();
    const list = installedFonts();
    return q ? list.filter((name) => name.toLowerCase().includes(q)) : list;
  }

  function goBackFromSettings() {
    if (view() === "settings" && taskbarDirty()) {
      unsavedPrompt.set(true);
      return;
    }
    view.set("devices");
  }

  async function loadHistory() {
    const pack = selectedPack();
    if (!pack) {
      historyData.set(null);
      return;
    }
    const seq = ++historyReqSeq;
    historyLoading.set(true);
    historyError.set("");
    try {
      const payload: any = await host.call("battery.history", {
        pack: pack.id,
        range: historyRange(),
      });
      if (seq !== historyReqSeq) return;
      historyData.set(payload);
    } catch (e: any) {
      if (seq !== historyReqSeq) return;
      historyData.set(null);
      historyError.set("读取电量历史失败: " + (e.message || e));
    } finally {
      if (seq === historyReqSeq) historyLoading.set(false);
    }
  }
  function openHistory() {
    historyHover.set(null);
    view.set("history");
    void loadHistory();
  }
  function setHistoryRange(range: string) {
    if (historyRange() === range) return;
    historyRange.set(range);
    historyHover.set(null);
    void loadHistory();
  }
  function historyPoints(): any[] {
    const d = historyData();
    return d && Array.isArray(d.points) ? d.points : [];
  }
  function historyForecast(): any[] {
    const d = historyData();
    return d && Array.isArray(d.forecast) ? d.forecast : [];
  }
  function historyShowForecast(): boolean {
    return historyRange() === "24h" && historyForecast().length > 0;
  }
  function historyRows(): any[] {
    const d = historyData();
    if (!d) return [];
    const rows: any[] = [];
    for (const p of d.points || []) {
      const pct = Number(p.pct);
      rows.push({
        t: Number(p.t),
        pct,
        actual: pct,
        forecast: null,
        charging: !!p.charging,
        kind: "actual",
      });
    }
    if (historyShowForecast()) {
      for (const p of d.forecast || []) {
        const pct = Number(p.pct);
        rows.push({
          t: Number(p.t),
          pct,
          actual: null,
          forecast: pct,
          charging: false,
          kind: "forecast",
        });
      }
    }
    rows.sort((a, b) => a.t - b.t);
    return rows;
  }
  function historyDomain(): [number, number] {
    const d = historyData();
    if (!d) return [0, 1];
    const now = Number(d.now || Math.floor(Date.now() / 1000));
    const start = now - Number(d.window_secs || 86400);
    let end = now;
    if (historyShowForecast()) {
      end = Math.max(end, now + Number(d.forecast_horizon_secs || 43200));
      for (const p of historyForecast()) end = Math.max(end, Number(p.t));
    }
    if (end <= start) end = start + 1;
    return [start, end];
  }
  function historyTicks(): number[] {
    const [start, end] = historyDomain();
    return [0, 0.25, 0.5, 0.75, 1].map((f) => Math.round(start + (end - start) * f));
  }
  function historyHoverRow(): any | null {
    const rows = historyRows();
    const index = historyHover();
    return index !== null && rows[index] ? rows[index] : null;
  }
  function historyLastActual(): any | null {
    const pts = historyPoints();
    return pts.length ? pts[pts.length - 1] : null;
  }

  async function discardTaskbarDraft() {
    unsavedPrompt.set(false);
    taskbarDirty.set(false);
    try {
      const tc: any = await host.call("taskbar.get");
      taskbarConfig.set(tc);
      taskbarNumberDrafts.set({});
      taskbarDirty.set(false);
      taskbarSaving.set(false);
      if (tc && typeof tc.background === "string" && tc.background.startsWith("#")) {
        taskbarBgInput.set(tc.background);
      } else {
        taskbarBgInput.set("");
      }
    } catch (e: any) {
      taskbarMsg.set("读取任务栏设置失败: " + (e.message || e));
    }
    view.set("devices");
  }

  async function undoTaskbarChanges() {
    if (!taskbarDirty() || taskbarSaving()) return;
    try {
      const tc: any = await host.call("taskbar.get");
      taskbarConfig.set(tc);
      taskbarNumberDrafts.set({});
      taskbarColorOpen.set(false);
      taskbarHelp.set("");
      taskbarDirty.set(false);
      taskbarSaving.set(false);
      if (tc && typeof tc.background === "string" && tc.background.startsWith("#")) {
        taskbarBgInput.set(tc.background);
      } else {
        taskbarBgInput.set("");
      }
      taskbarMsg.set("已撤销未保存修改");
    } catch (e: any) {
      taskbarMsg.set("撤销失败: " + (e.message || e));
    }
  }

  async function applyAccent(value: string) {
    const raw = String(value || "").trim();
    if (!raw) {
      themeMsg.set("请输入 #RRGGBB 自定义颜色");
      return;
    }
    try {
      const r: any = await host.call("theme.save", { accent: raw });
      themeAccent.set(r.accent);
      themeMsg.set("主题色已应用");
      if (String(r.accent).startsWith("#")) themeCustom.set(r.accent);
    } catch (e: any) {
      themeMsg.set("保存主题色失败: " + (e.message || e));
    }
  }

  function setSidebarWidth(size: any) {
    const n = Math.round(Number(size));
    if (!Number.isFinite(n)) return;
    sidebarWidth.set(Math.min(480, Math.max(220, n)));
    if (sidebarSaveTimer) clearTimeout(sidebarSaveTimer);
    sidebarSaveTimer = setTimeout(() => {
      sidebarSaveTimer = null;
      host.call("theme.save", { sidebar_width: sidebarWidth() }).catch(() => {});
    }, 300);
  }

  function iconOverrideFor(packId: string) {
    return (taskbarConfig()?.icons || {})[packId] || { mode: "auto", path: "" };
  }

  function effectiveIconMode() {
    const mode = iconOverrideFor(iconEditorPack()).mode;
    if (mode !== "auto") return mode;
    const dev = iconEditorDevice();
    if (dev?.packIcon) return "__pack_icon";
    return String(dev?.deviceType || "");
  }

  function deviceFeatureTags(dev: any) {
    const tags: string[] = [];
    if (!dev) return tags;
    tags.push(dev.readable ? "可回读" : "只写");
    if (dev.writable) tags.push("可配置");
    if (dev.operable) tags.push("可操作");
    if (dev.battery) tags.push("电量");
    if (dev.chargingStatus) tags.push("充电状态");
    if (dev.hasUi) tags.push("自定义界面");
    return tags;
  }

  function deviceDisplayName(dev: any, fallback?: string) {
    const id = String(dev?.id || "");
    const custom = String(taskbarConfig()?.device_overrides?.[id]?.name || "").trim();
    return custom || String(fallback ?? dev?.name ?? id);
  }

  function setIconOverride(packId: string, patch: any) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    const icons = { ...(cfg.icons || {}) };
    icons[packId] = { ...iconOverrideFor(packId), ...patch };
    taskbarConfig.set({ ...cfg, icons });
    taskbarSaveSeq++;
    if (taskbarSaveTimer) clearTimeout(taskbarSaveTimer);
    taskbarSaveTimer = setTimeout(() => {
      taskbarSaveTimer = null;
      saveTaskbarConfig();
    }, 150);
  }

  function clearIconOverride(packId: string) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    const icons = { ...(cfg.icons || {}) };
    delete icons[packId];
    taskbarConfig.set({ ...cfg, icons });
    taskbarSaveSeq++;
    if (taskbarSaveTimer) clearTimeout(taskbarSaveTimer);
    taskbarSaveTimer = setTimeout(() => {
      taskbarSaveTimer = null;
      saveTaskbarConfig();
    }, 150);
  }

  function deviceOverrideFor(packId: string) {
    return (taskbarConfig()?.device_overrides || {})[packId] || {
      hidden: false,
      name: "",
      alert_threshold: null,
      alerts_disabled: false,
    };
  }

  function setDeviceOverride(packId: string, patch: any) {
    const cfg = taskbarConfig();
    if (!cfg) return;
    const overrides = { ...(cfg.device_overrides || {}) };
    overrides[packId] = { ...deviceOverrideFor(packId), ...patch };
    taskbarConfig.set({ ...cfg, device_overrides: overrides });
    taskbarSaveSeq++;
    if (taskbarSaveTimer) clearTimeout(taskbarSaveTimer);
    taskbarSaveTimer = setTimeout(() => {
      taskbarSaveTimer = null;
      saveTaskbarConfig();
    }, 150);
  }

  async function chooseTaskbarIcon(packId: string) {
    try {
      const r: any = await host.call("taskbar.pickIcon", {}, { timeout: 0 });
      if (r && r.path) {
        setIconOverride(packId, { mode: "custom", path: r.path });
        taskbarMsg.set("已选择图片，正在自动保存…");
      }
    } catch (e: any) {
      taskbarMsg.set("选择图片失败: " + (e.message || e));
    }
  }

  async function openIconEditor(packId: string) {
    try {
      // Always read the saved config here: unsaved Settings-page drafts must
      // not be written accidentally by the icon modal's auto-save.
      const tc: any = await host.call("taskbar.get");
      taskbarConfig.set(tc);
      taskbarNumberDrafts.set({});
      taskbarDirty.set(false);
      taskbarSaving.set(false);
      if (tc && typeof tc.background === "string" && tc.background.startsWith("#")) {
        taskbarBgInput.set(tc.background);
      } else {
        taskbarBgInput.set("");
      }
      await refreshIconPreviews();
      try {
        const choiceResult: any = await host.call("taskbar.iconChoices", { pack: packId });
        iconChoices.set(choiceResult?.choices || {});
      } catch (_) {
        iconChoices.set({});
      }
    } catch (e: any) {
      status.set("读取任务栏设置失败: " + (e.message || e));
      return;
    }
    iconEditorPack.set(packId);
    taskbarMsg.set("");
  }

  function closeIconEditor() {
    iconEditorPack.set("");
    iconChoices.set({});
    taskbarMsg.set("");
  }

  async function scanSettings() {
    settingsScan.set(["正在校验…"]);
    try {
      const r: any = await host.call("settings.scan", { path: settingsPath() });
      const lines: string[] = [];
      const packs = r.packs || [];
      if (packs.length > 0) lines.push("✓ 找到 " + packs.length + " 个设备包");
      if (r.error) lines.push("✗ " + r.error);
      for (const p of packs) {
        lines.push(
          p.error
            ? "✗ " + (p.id || "(无法解析)") + "  " + p.error
            : "✓ " + p.name + "  " + p.id + "  v" + p.version + "  " + (p.readable ? "可回读" : "只写"),
        );
      }
      lines.push("设备包目录：" + r.devicesDir);
      lines.push(
        r.stateFile
          ? "该目录已有 state.toml（沿用，不会被覆盖）"
          : "该目录还没有 state.toml（应用时会从当前目录复制一份，原文件保留）",
      );
      settingsScan.set(lines);
    } catch (e: any) {
      settingsScan.set(["✗ " + (e.message || e)]);
    }
  }

  async function openDir() {
    try {
      await host.call("settings.openDir", { path: settingsPath() });
    } catch (e: any) {
      settingsMsg.set("打开目录失败: " + (e.message || e));
    }
  }

  async function loadPackManager() {
    try {
      const st: any = await host.call("packs.manager");
      packManager.set(st);
    } catch (e: any) {
      packManagerMsg.set("读取设备包状态失败: " + (e.message || e));
    }
  }

  async function reloadPackListAndManager() {
    const list: any = await host.call("packs.list");
    packs.set(list);
    await refreshIconPreviews();
    await loadPackManager();
  }

  async function confirmTrustPack() {
    const target = trustPrompt();
    if (!target) return;
    try {
      await host.call("packs.trust", { pack: target.id, mode: trustAlways() ? "always" : "version" });
      trustPrompt.set(null);
      await reloadPackListAndManager();
      const next = packs().find((x: any) => x.id === target.id);
      if (next) await selectPack(next.id);
    } catch (e: any) {
      trustPrompt.set(null);
      status.set("记录设备包信任失败: " + (e.message || e));
    }
  }

  async function untrustPack(id: string) {
    try {
      await host.call("packs.untrust", { pack: id });
      if (selected() === id) {
        selected.set("");
        deviceHtml.set("");
        deviceOrigin.set("");
        deviceBaseUrl.set("");
        devicePackage.set("");
        deviceSession.set("");
        deviceShim.set(deviceShimFor(""));
        status.set("已撤销信任；请重新选择设备包并确认后再加载。");
      }
      await reloadPackListAndManager();
    } catch (e: any) {
      packManagerMsg.set("撤销信任失败: " + (e.message || e));
    }
  }

  async function reloadAfterPackChange(message: string) {
    restarting.set(true);
    try {
      await host.call("packs.reload");
      selected.set("");
      deviceHtml.set("");
      deviceOrigin.set("");
      deviceBaseUrl.set("");
      devicePackage.set("");
      deviceSession.set("");
      deviceShim.set(deviceShimFor(""));
      await reloadPackListAndManager();
      try {
        const st: any = await host.call("settings.get");
        settings.set(st);
      } catch (_) {
        // 设置页摘要刷新失败不阻塞设备包重载
      }
      if (view() === "devices") {
        const list = packs();
        const first = list.find((p: any) => p.supportedHere) || list[0];
        if (first) await selectPack(first.id);
      }
      packManagerMsg.set(message);
    } catch (e: any) {
      packManagerMsg.set("设备包已安装，但重新加载失败: " + (e.message || e) + "；请手动重启 CrossHid。");
    } finally {
      restarting.set(false);
    }
  }

  async function importPackZip() {
    if (packManagerBusy() || restarting()) return;
    packManagerBusy.set(true);
    packManagerMsg.set("请选择设备包 ZIP 文件…");
    try {
      // Phase 1: the native file picker, ZIP extraction and validation can
      // easily exceed the default 30s RPC timeout (a user may take their time
      // choosing a file). HostCall timeout 0 means "wait as long as it takes".
      const r: any = await host.call("packs.prepareZip", {}, { timeout: 0 });
      if (!r || r.cancelled) {
        packManagerMsg.set("未选择 ZIP 文件。");
        return;
      }
      zipTrustAlways.set(false);
      preparedZip.set(r);
      packManagerMsg.set("ZIP 已解析并通过校验：请确认是否信任，再安装并重新加载设备包。");
    } catch (e: any) {
      packManagerMsg.set("解析失败: " + (e.message || e));
    } finally {
      packManagerBusy.set(false);
    }
  }

  async function cancelPreparedZip() {
    const pending = preparedZip();
    if (!pending) return;
    preparedZip.set(null);
    try {
      await host.call("packs.cancelZip", { token: pending.token });
      packManagerMsg.set("已取消导入，未安装任何设备包。");
    } catch (e: any) {
      packManagerMsg.set("取消导入失败: " + (e.message || e));
    }
  }

  async function confirmPreparedZip() {
    const pending = preparedZip();
    if (!pending || zipTrustBusy()) return;
    zipTrustBusy.set(true);
    try {
      const mode = zipTrustAlways() ? "always" : "version";
      const r: any = await host.call("packs.commitZip", { token: pending.token, mode });
      preparedZip.set(null);
      await reloadAfterPackChange((r.message || "设备包已导入并信任") + "，已信任并重新加载设备包。");
    } catch (e: any) {
      preparedZip.set(null);
      packManagerMsg.set("导入失败: " + (e.message || e));
    } finally {
      zipTrustBusy.set(false);
    }
  }

  async function installOfficialPacks() {
    if (packManagerBusy() || restarting()) return;
    packManagerBusy.set(true);
    packManagerMsg.set("正在连接 GitHub Releases 检查官方设备包…");
    try {
      // GitHub download + extraction can exceed 30s on slow networks; do not
      // turn a successful install into a UI timeout error.
      const r: any = await host.call("packs.installOfficial", {}, { timeout: 0 });
      const done = r.message || (r.upToDate ? "官方设备包已是最新版本。" : "官方设备包已安装/更新。");
      if (!r.upToDate && r.installed && r.installed.length > 0) {
        await reloadAfterPackChange(done + "（已重新加载设备包）");
      } else {
        packManagerMsg.set(done);
        await loadPackManager();
      }
    } catch (e: any) {
      packManagerMsg.set("官方设备包更新失败: " + (e.message || e));
    } finally {
      packManagerBusy.set(false);
    }
  }

  async function openOfficialReleases() {
    try {
      await host.call("packs.openReleases", {});
      packManagerMsg.set("已打开 GitHub Releases 页面；可下载运行时 ZIP 后点击「导入 ZIP…」。");
    } catch (e: any) {
      packManagerMsg.set("打开 GitHub Releases 失败: " + (e.message || e));
    }
  }

  async function restartApp() {
    restarting.set(true);
    settingsMsg.set("正在重启…");
    try {
      await host.call("app.restart");
    } catch (e: any) {
      settingsMsg.set("重启失败: " + (e.message || e));
      restarting.set(false);
    }
  }
  init();
  refreshTray();
  setInterval(pollListen, 2000);
  setInterval(refreshTray, 2000);
  setInterval(() => {
    if (view() === "history") void loadHistory();
  }, 30000);

  return (
    <View class="flex-1 flex-col" style={{ backgroundColor: "#14161a", position: "relative" }}>
      <View class="flex-row items-center gap-3 px-5 py-3 border-b" style={{ borderColor: "#2a2f37" }}>
        <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>CrossHid</Text>
        <Text class="text-xs" style={{ color: "#8b93a1" }}>跨品牌键鼠配置 · 设备知识全部来自设备包</Text>
        <View class="flex-1" />
        {view() !== "devices" ? (
          <View
            class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
            style={{ borderColor: "#3a414c" }}
            onPress={goBackFromSettings}
          >
            <Text class="text-xs" style={{ color: "#e6e8ec" }}>← 返回设备列表</Text>
          </View>
        ) : null}
        {OVERLAYS_ENABLED ? (
          <View
            class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
            style={{ borderColor: "#3a414c" }}
            onPress={openOverlayEditor}
          >
            <Text class="text-xs" style={{ color: "#8b93a1" }}>悬浮窗</Text>
          </View>
        ) : null}
        {view() === "devices" && selectedPack() ? (
          <View
            class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
            style={{ borderColor: "#3a414c" }}
            onPress={openHistory}
          >
            <Text class="text-xs" style={{ color: "#c7cdd6" }}>电量历史</Text>
          </View>
        ) : null}
        <View
          class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
          style={{ borderColor: "#3a414c" }}
          onPress={openSettings}
        >
          <Text class="text-xs" style={{ color: "#c7cdd6" }}>设置</Text>
        </View>
      </View>
      <ResizablePanelGroup
        axis="horizontal"
        class="flex-1"
        handleClass="w-[3px] bg-[#2a2f37] group-hover:bg-[#3a414c] group-active:bg-[#5a6575]"
        handleAccessibilityLabel="调整设备列表宽度"
      >
        <ResizablePanel
          size={sidebarWidth()}
          minSize={220}
          maxSize={420}
          fixed
          visible={view() === "devices"}
          onResize={({ size }: any) => setSidebarWidth(size)}
        >
        <View class="flex-1 p-3 gap-2">
          {packs().length === 0 ? (
            <Text class="text-xs" style={{ color: "#8b93a1" }}>尚未安装设备包</Text>
          ) : null}
          <Scroll class="flex-1">
            <View class="gap-2">
              {packs().map((p: any) => (
                <View
                  class="rounded-lg border px-3 py-2 flex-row items-center gap-2"
                  style={{
                    backgroundColor: "#1b1e24",
                    borderColor: selected() === p.id ? accent() : "#3a414c",
                    opacity: p.supportedHere === false ? 0.45 : 1,
                  }}
                >
                  {iconPreviews()[p.id] ? (
                    <Image class="w-7 h-7" src={iconPreviews()[p.id]} />
                  ) : (
                    <View class="w-7 h-7" />
                  )}
                  <View
                    class="flex-1 gap-1 cursor-pointer hover:brightness-110 active:brightness-90"
                    onPress={() => selectPack(p.id)}
                  >
                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>{deviceDisplayName(p)}</Text>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>
                      {p.vendor} {p.model} · {p.supportedHere ? (p.readable ? "可回读" : "只写 · 显示上次设置") : "当前系统不支持"}
                    </Text>
                  </View>
                  <View
                    class="rounded-md border px-2 cursor-pointer hover:brightness-110 active:brightness-90"
                    style={{ borderColor: "#3a414c" }}
                    onPress={() => openIconEditor(p.id)}
                  >
                    <Text class="text-base" style={{ color: "#c7cdd6" }}>⋮</Text>
                  </View>
                </View>
              ))}
            </View>
          </Scroll>
        </View>
        </ResizablePanel>

        <ResizablePanel>
        <View class="flex-1 px-5 py-4 gap-2">
        {view() === "devices" && selectedPack() && selectedPack().source !== "github" ? (
          <View
            class="rounded-lg border px-4 py-2"
            style={{ backgroundColor: "#3a2a10", borderColor: "#b7791f" }}
          >
            <Text class="text-xs font-semibold" style={{ color: "#f6c177" }}>
              第三方设备包 · 未经官方审核 · {packSourceLabel(selectedPack().source)} · 请确认来源可信
              {selectedPack().trustMode === "always" ? " · 开发模式信任" : ""}
            </Text>
          </View>
        ) : null}
        {view() === "history" ? (
          <Scroll class="flex-1">
            <View class="gap-3 pb-4 pr-1">
              <View class="rounded-xl p-4 gap-3 border" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}>
                <View class="flex-row items-center gap-3 flex-wrap">
                  <View class="gap-0.5">
                    <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>电量历史</Text>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>
                      {selectedPack() ? deviceDisplayName(selectedPack()) : ""} · 本地记录 · 30 天保留
                    </Text>
                  </View>
                  <View class="flex-1" />
                  {[
                    { key: "24h", label: "24 小时" },
                    { key: "7d", label: "7 天" },
                    { key: "30d", label: "30 天" },
                  ].map((r: any) => (
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: historyRange() === r.key ? accent() : "#3a414c",
                        backgroundColor: historyRange() === r.key ? accentSolid() : "transparent",
                      }}
                      onPress={() => setHistoryRange(r.key)}
                    >
                      <Text class="text-xs" style={{ color: historyRange() === r.key ? "#e6e8ec" : "#c7cdd6" }}>{r.label}</Text>
                    </View>
                  ))}
                  <View
                    class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                    style={{ borderColor: "#3a414c" }}
                    onPress={() => void loadHistory()}
                  >
                    <Text class="text-xs" style={{ color: "#c7cdd6" }}>{historyLoading() ? "刷新中…" : "刷新"}</Text>
                  </View>
                </View>
                {historyError() ? (
                  <Text class="text-xs" style={{ color: "#d95555" }}>{historyError()}</Text>
                ) : null}
                {historyLoading() && !historyData() ? (
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>正在读取电量历史…</Text>
                ) : null}
                {historyData() ? (
                  <View class="gap-3">
                    <View class="flex-row flex-wrap gap-3">
                      <View class="flex-1 min-w-[170px] rounded-lg border p-3 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>最近电量</Text>
                        <Text class="text-2xl font-semibold" style={{ color: accent() }}>
                          {historyLastActual() ? `${historyLastActual().pct}%` : "—"}
                        </Text>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>
                          {historyLastActual() ? historyFullTime(Number(historyLastActual().t)) : "暂无采样"}
                        </Text>
                      </View>
                      <View class="flex-1 min-w-[170px] rounded-lg border p-3 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>区间样本</Text>
                        <Text class="text-2xl font-semibold" style={{ color: "#e6e8ec" }}>{historyPoints().length}</Text>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>
                          {historyRange() === "24h" ? "最近 24 小时" : historyRange() === "7d" ? "最近 7 天" : "最近 30 天"}
                          {historyData().summary && Number(historyData().summary.charging_count || 0) > 0 ? ` · 充电样本 ${historyData().summary.charging_count}` : ""}
                        </Text>
                      </View>
                      <View class="flex-1 min-w-[210px] rounded-lg border p-3 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>预计剩余</Text>
                        <Text class="text-base font-semibold" style={{ color: historyData().eta_text ? accent() : "#8b93a1" }}>
                          {historyData().eta_text || "暂时无法估算"}
                        </Text>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>
                          {historyData().eta_text ? "基于最近 24 小时保守趋势" : "需最近 24h 至少 4 个非充电样本、跨度 ≥2h、净下降 ≥3%"}
                        </Text>
                      </View>
                    </View>
                    {historyPoints().length === 0 ? (
                      <View class="rounded-lg border items-center p-6 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                        <Text class="text-sm" style={{ color: "#c7cdd6" }}>该时间范围暂无电量历史</Text>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>保持 CrossHid 在后台运行，电量读数会大约每 30 分钟记录一次。</Text>
                      </View>
                    ) : historyPoints().length === 1 ? (
                      <View class="rounded-lg border p-6 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                        <Text class="text-sm" style={{ color: "#c7cdd6" }}>
                          目前只有 1 个采样点：{historyPoints()[0].pct}% · {historyFullTime(Number(historyPoints()[0].t))}
                        </Text>
                        <Text class="text-xs" style={{ color: "#8b93a1" }}>至少 2 个采样点后才会显示历史曲线。</Text>
                      </View>
                    ) : (
                      <View class="gap-2">
                        <View class="flex-row items-center flex-wrap gap-4">
                          <View class="flex-row items-center gap-1">
                            <View class="w-4 h-[2px]" style={{ backgroundColor: accent() }} />
                            <Text class="text-xs" style={{ color: "#c7cdd6" }}>实际采样</Text>
                          </View>
                          {historyShowForecast() ? (
                            <View class="flex-row items-center gap-1">
                              <View class="w-4 h-[2px]" style={{ backgroundColor: "#8b93a1" }} />
                              <Text class="text-xs" style={{ color: "#8b93a1" }}>预测（未来 12 小时，按保守趋势）</Text>
                            </View>
                          ) : null}
                          <View class="flex-1" />
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>悬停 / 方向键查看采样点</Text>
                        </View>
                        <View class="w-full h-[290px]" style={{ paddingLeft: 40, paddingRight: 12, paddingTop: 6, paddingBottom: 24 }}>
                          <Plot
                            data={historyRows()}
                            x="t"
                            y="pct"
                            xScale={{ type: "linear", domain: historyDomain() }}
                            yScale={{ type: "linear", domain: [0, 100] }}
                            crossLineClass="w-px bg-[#5a6575]"
                            dotClass="size-2 rounded-full bg-[#e6e8ec]"
                            accessibilityLabel="电量历史曲线"
                            onHoverChange={({ index }: any) => historyHover.set(index)}
                            tooltipContent={
                              <View class="rounded-md border px-2 py-1 gap-0.5" style={{ backgroundColor: "#14161a", borderColor: "#3a414c" }}>
                                {historyHoverRow() ? (
                                  <View class="gap-0.5">
                                    <Text class="text-xs" style={{ color: "#8b93a1" }}>{historyFullTime(Number(historyHoverRow().t))}</Text>
                                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>
                                      {historyHoverRow().pct}% · {historyHoverRow().kind === "forecast" ? "预测" : historyHoverRow().charging ? "充电中" : "未充电"}
                                    </Text>
                                  </View>
                                ) : (
                                  <Text class="text-xs" style={{ color: "#8b93a1" }}>悬停查看采样点</Text>
                                )}
                              </View>
                            }
                            class="w-full h-full"
                          >
                            <Grid y={[0, 25, 50, 75, 100]} class="stroke-[#2a2f37]" />
                            <Area y1="actual" curve="linear" style={{ fill: accent(), opacity: 0.14 }} />
                            <Line y="actual" curve="linear" style={{ stroke: accent(), strokeWidth: 2 }} />
                            {historyShowForecast() ? (
                              <Line y="forecast" curve="linear" style={{ stroke: "#8b93a1", strokeWidth: 1.5, strokeDasharray: "5 4" }} />
                            ) : null}
                            <PlotAxis
                              placement="left"
                              tickValues={[0, 25, 50, 75, 100]}
                              format={(v: any) => `${Math.round(Number(v))}%`}
                              labelClass="text-[11px] text-[#8b93a1]"
                              labelStyle={{ width: 38, height: 16 }}
                            />
                            <PlotAxis
                              placement="bottom"
                              tickValues={historyTicks()}
                              format={(v: any, i: number) => historyAxisTime(Number(v), historyRange(), i)}
                              labelClass="text-[11px] text-[#8b93a1]"
                              labelStyle={{ width: 76, height: 16 }}
                            />
                          </Plot>
                        </View>
                        <View class="rounded-lg border px-3 py-2" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                          {historyHoverRow() ? (
                            <View class="flex-row items-center flex-wrap gap-3">
                              <Text class="text-xs" style={{ color: "#8b93a1" }}>{historyFullTime(Number(historyHoverRow().t))}</Text>
                              <Text class="text-sm font-semibold" style={{ color: accent() }}>{historyHoverRow().pct}%</Text>
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>
                                {historyHoverRow().kind === "forecast" ? "预测值（非实测）" : historyHoverRow().charging ? "充电中" : "未充电"}
                              </Text>
                            </View>
                          ) : (
                            <Text class="text-xs" style={{ color: "#8b93a1" }}>
                              将鼠标悬停在曲线上（或聚焦后用 ← / →）查看每个采样点的时间、电量和充电状态。
                            </Text>
                          )}
                        </View>
                      </View>
                    )}
                  </View>
                ) : null}
              </View>
            </View>
          </Scroll>
        ) : view() === "settings" ? (
          <Scroll class="flex-1">
          <View class="gap-3 pb-4 pr-1">
            <View class="rounded-xl p-4 gap-2 border" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}>
              <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>设备包</Text>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                设备支持由独立的设备包提供。推荐直接安装/更新官方设备包；也可以导入自己信任的运行时 ZIP。导入的第三方包会单独标记来源，设备界面只通过受限设备能力桥访问设备；请只导入可信来源。全程不需要 Git 或命令行。
              </Text>
              <View class="flex-row flex-wrap gap-2 items-center">
                <View
                  class="rounded-lg px-4 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{ backgroundColor: packManagerBusy() || restarting() ? "rgba(255,255,255,0.05)" : accentSolid() }}
                  onPress={() => { if (!packManagerBusy() && !restarting()) installOfficialPacks(); }}
                >
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>{packManagerBusy() ? "处理中…" : "安装 / 更新官方设备包"}</Text>
                </View>
                <View
                  class="rounded-lg border px-4 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20"
                  style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37", opacity: packManagerBusy() || restarting() ? 0.5 : 1 }}
                  onPress={() => { if (!packManagerBusy() && !restarting()) importPackZip(); }}
                >
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>导入 ZIP…</Text>
                </View>
                <View
                  class="rounded-lg border px-4 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20"
                  style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}
                  onPress={openOfficialReleases}
                >
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>打开发布页</Text>
                </View>
              </View>
              {packManagerMsg() ? (
                <Text class="text-xs" style={{ color: /失败|错误|无法|拒绝|不匹配|不支持/.test(packManagerMsg()) ? "#d95555" : "#8b93a1" }}>
                  {packManagerMsg()}
                </Text>
              ) : null}
              {packManager() && packManager().installed && packManager().installed.length > 0 ? (
                <View class="gap-1">
                  {packManager().installed.map((p: any) => (
                    <View class="flex-row items-center gap-2">
                      <View class="flex-1">
                        <Text class="text-xs" style={{ color: p.error ? "#d95555" : "#c7cdd6" }}>
                          {p.error ? "✗ " + p.id + "：" + p.error : "✓ " + p.name + "  v" + p.version + (p.supportedHere ? "" : "（当前系统不支持）") + " · " + packSourceLabel(p.source)}
                        </Text>
                        {!p.error ? (
                          <Text class="text-xs" style={{ color: p.source !== "github" && !p.trusted ? "#f6c177" : "#8b93a1" }}>
                            {packTrustLabel(p)}
                          </Text>
                        ) : null}
                      </View>
                      {p.source !== "github" && p.trusted ? (
                        <View
                          class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                          style={{ borderColor: "#5a6575", backgroundColor: "#22262e" }}
                          onPress={() => untrustPack(p.id)}
                        >
                          <Text class="text-xs" style={{ color: "#c7cdd6" }}>撤销信任</Text>
                        </View>
                      ) : null}
                    </View>
                  ))}
                </View>
              ) : (
                <Text class="text-xs" style={{ color: "#8b93a1" }}>当前数据目录里还没有设备包。</Text>
              )}
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                官方源：GitHub Releases（cpf23333/crosshid-devices）。设备包始终只安装在当前数据目录的 devices\ 下；替换前会备份旧包。
              </Text>
            </View>
            <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>设置 · 数据目录</Text>
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              设备包放在 &lt;数据目录&gt;\devices\（每个设备一个含 device.toml 的子目录）；state.toml 与 backup\ 也在这个目录下。
            </Text>
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              数据目录变更需点击「应用数据目录」；主题色即时生效；任务栏设置修改后点击「保存任务栏设置」生效。
            </Text>
            <View class="rounded-xl p-4 gap-2 border" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>当前生效目录</Text>
              <Text class="text-base font-medium" style={{ color: "#e6e8ec" }}>{settings() ? settings().dataDir : ""}</Text>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                {settings()
                  ? "来源：" + settings().source + " · 设备包 " + settings().packCount + " 个 · 配置文件 " + settings().settingsFile
                  : ""}
              </Text>
              {settings() && settings().envOverride ? (
                <Text class="text-amber-400 text-xs">
                  ⚠ 环境变量 CROSSHID_DATA_DIR 正在覆盖配置，应用按钮不会生效。
                </Text>
              ) : null}
            </View>
            <View class="gap-2">
              <Text class="text-xs" style={{ color: "#8b93a1" }}>修改数据目录</Text>
              <Input
                class="h-10 rounded-lg px-3"
                style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                value={settingsPath()}
                onChange={(e: any) => settingsPath.set(e.value)}
                placeholder="数据目录绝对路径"
              />
              <View class="flex-row gap-2 items-center">
                <View
                  class="rounded-lg px-4 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{
                    backgroundColor:
                      (settings() && settings().envOverride) || restarting()
                        ? "rgba(255,255,255,0.05)"
                        : accentSolid(),
                  }}
                  onPress={() => {
                    if (!(settings() && settings().envOverride)) applySettings(false);
                  }}
                >
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>应用数据目录</Text>
                </View>
                <View class="rounded-lg border px-4 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }} onPress={() => applySettings(true)}>
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>恢复默认</Text>
                </View>
                <View class="rounded-lg border px-4 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }} onPress={scanSettings}>
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>校验</Text>
                </View>
                <View class="rounded-lg border px-4 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20" style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }} onPress={openDir}>
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>打开目录</Text>
                </View>
              </View>
              <Text class="text-amber-400 text-xs">{settingsMsg()}</Text>
              {settingsScan().map((line: string) => (
                <Text
                  class="text-xs"
                  style={{
                    color: line.startsWith("✗")
                      ? "#d95555"
                      : line.startsWith("✓")
                        ? accent()
                        : "#8b93a1",
                  }}
                >
                  {line}
                </Text>
              ))}
              {settingsChanged() ? (
                <View class="rounded-lg px-4 py-2 self-start cursor-pointer hover:brightness-110 active:brightness-90" style={{ backgroundColor: accentSolid() }} onPress={restartApp}>
                  <Text class="text-sm" style={{ color: "#e6e8ec" }}>立即重启</Text>
                </View>
              ) : null}
            </View>
            <View class="rounded-lg border p-3 gap-2 mt-4" style={{ borderColor: "#2a2f37" }}>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>主题色</Text>
              <View class="flex-row flex-wrap gap-2 items-center">
                {[
                  ["green", "绿色"],
                  ["blue", "蓝色"],
                  ["orange", "橙色"],
                  ["purple", "紫色"],
                ].map(([value, label]) => (
                  <View
                    class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                    style={{
                      borderColor: themeAccent() === value ? accent() : "#3a414c",
                      backgroundColor: themeAccent() === value ? accentSolid() : "transparent",
                    }}
                    onPress={() => {
                      themeCustom.set("");
                      themeMsg.set("");
                      applyAccent(value);
                    }}
                  >
                    <Text class="text-xs" style={{ color: themeAccent() === value ? accentText() : "#c7cdd6" }}>{label}</Text>
                  </View>
                ))}
                <Input
                  class="w-28 h-8 rounded-md px-2"
                  style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                  value={themeCustom()}
                  onChange={(e: any) => themeCustom.set(e.value)}
                  placeholder="#RRGGBB"
                />
                <View
                  class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{ borderColor: "#3a414c", backgroundColor: "#1b1e24" }}
                  onPress={() => applyAccent(themeCustom())}
                >
                  <Text class="text-xs" style={{ color: "#e6e8ec" }}>应用自定义色</Text>
                </View>
              </View>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                只影响主窗口外壳（选中边框、主按钮、强调文字）；设备包自带 HTML 配色不变。即时生效。
              </Text>
              {themeMsg() ? <Text class="text-xs" style={{ color: "#8b93a1" }}>{themeMsg()}</Text> : null}
            </View>
            <View class="rounded-lg border p-4 gap-3 mt-4" style={{ borderColor: "#2a2f37" }}>
              <View class="flex-row items-center justify-between gap-3">
                <View class="gap-1 flex-1">
                  <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>任务栏电量条（Windows）</Text>
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>
                    {taskbarConfig()?.enabled
                      ? "修改后点击底部「保存任务栏设置」，约 1 秒内生效。"
                      : "当前已关闭；下方设置仍可调整，开启并保存后生效。"}
                  </Text>
                </View>
                <View
                  class="rounded-md border px-3 py-2 cursor-pointer hover:brightness-110 active:brightness-90 flex-row items-center gap-2"
                  style={{
                    borderColor: taskbarConfig()?.enabled ? accent() : "#3a414c",
                    backgroundColor: taskbarConfig()?.enabled ? accentSolid() : "#14161a",
                  }}
                  onPress={() => taskbarField("enabled", !taskbarConfig()?.enabled)}
                >
                  <Text class="text-xs font-semibold" style={{ color: taskbarConfig()?.enabled ? "#e6e8ec" : "#c7cdd6" }}>启用任务栏电量条</Text>
                  <View
                    class="rounded-md px-2 py-0.5"
                    style={{ backgroundColor: taskbarConfig()?.enabled ? "rgba(0,0,0,0.25)" : "#2a2f37" }}
                  >
                    <Text class="text-xs font-semibold" style={{ color: taskbarConfig()?.enabled ? "#e6e8ec" : "#8b93a1" }}>
                      {taskbarConfig()?.enabled ? "开" : "关"}
                    </Text>
                  </View>
                </View>
              </View>
              {taskbarConfig() ? (
                <View class="gap-2" style={{ opacity: taskbarConfig().enabled ? 1 : 0.55 }}>
                  <View class="flex-row items-center gap-2 mt-1">
                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>显示与布局</Text>
                    <View
                      class="rounded-md border w-6 h-6 items-center justify-center cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: taskbarHelp() === "appearance" ? accent() : "#3a414c",
                        backgroundColor: taskbarHelp() === "appearance" ? accentSolid() : "transparent",
                      }}
                      onPress={() => toggleTaskbarHelp("appearance")}
                    >
                      <Text class="text-xs font-semibold" style={{ color: taskbarHelp() === "appearance" ? "#e6e8ec" : "#8b93a1" }}>?</Text>
                    </View>
                  </View>
                  {taskbarHelp() === "appearance" ? (
                    <View class="rounded-md p-2" style={{ backgroundColor: "#14161a" }}>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>
                        显示形式：纯文字、图标 + 名称 + 电量，或图标 + 电量（省空间，保留百分比和充电 ⚡）。背景 auto 自动采样任务栏颜色，none 透明，也可在调色盘里选择自定义颜色。「显示任务栏」支持多选：勾选多个显示器后会同时在各自任务栏显示电量条；取消勾选该显示器即不显示；「刷新显示器」会重新枚举当前任务栏（新显示器默认不勾选，不会自动显示控件）。布局字段同时作为各显示器的全局默认；下方「每显示器独立覆盖」可为每个显示器单独设置样式、锚点、背景、对齐、偏移、相邻间距、每行/列设备数和最多设备；留空或选继承则使用全局值；自定义背景色仍在 taskbar.toml 中设置。设备顺序控制排序，最多设备控制显示数量。水平任务栏「每行设备数」决定每行最多几个设备并自动换行；垂直任务栏「每列设备数」决定每列最多几个，任务栏太窄放不下多列时自动退为单列。偏移正值朝任务栏左端/上端移动。内容排版与间距的单位均为 px：名称与电量间距只作用于单个设备内部，且两端对齐方式不同时可能由两端布局决定；设备间距是相邻设备列之间的间距，行间距是多行之间的间距，控件外边距是条窗口内部四周的留白。与相邻项间距是条与相邻任务栏小组件（或任务栏端点）之间的外部间隙，默认 8px；设为 0 可贴合 TrafficMonitor 窗口，若仍有空隙则来自其窗口自身透明边距。垂直堆叠布局同样使用这些间距/边距。数值框旁出现 ↺ 表示当前值已偏离默认，可点击恢复该字段默认值；分组标题的「恢复默认」一次恢复全部排版/间距字段。
                      </Text>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>显示形式</Text>
                    {[
                      ["text", "纯文字"],
                      ["icon", "图标 + 名称 + 电量"],
                      ["compact", "图标 + 电量（省空间）"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().style || "text") === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().style || "text") === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("style", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().style || "text") === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>背景</Text>
                    {[
                      ["auto", "自动"],
                      ["none", "透明"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: taskbarConfig().background === value ? accent() : "#3a414c",
                          backgroundColor: taskbarConfig().background === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => {
                          taskbarBgInput.set("");
                          taskbarField("background", value);
                        }}
                      >
                        <Text class="text-xs" style={{ color: taskbarConfig().background === value ? accentText() : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90 flex-row items-center gap-2"
                      style={{ borderColor: "#3a414c", backgroundColor: "#1b1e24" }}
                      onPress={() => taskbarColorOpen.set(!taskbarColorOpen())}
                    >
                      <View
                        class="w-4 h-4 rounded-sm border items-center justify-center"
                        style={{ backgroundColor: taskbarCustomColor() || "#14161a", borderColor: "#5a6575" }}
                      >
                        {taskbarCustomColor() ? null : (
                          <Text class="text-xs" style={{ color: "#8b93a1", lineHeight: 12 }}>+</Text>
                        )}
                      </View>
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>
                        {taskbarColorOpen() ? "收起调色" : "调色…"}
                      </Text>
                    </View>
                  </View>
                  {taskbarColorOpen() ? (
                    <View
                      class="rounded-md border p-3"
                      style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37", width: 320 }}
                    >
                        <ColorPicker
                          value={taskbarPickerColor()}
                          format="hex"
                          onChange={(e: any) => applyTaskbarPick(e)}
                        >
                          <View class="gap-3">
                            <ColorArea class="w-72 h-32 rounded-md" />
                            {([
                              ["R", "red"],
                              ["G", "green"],
                              ["B", "blue"],
                            ] as const).map(([label, channel]) => (
                              <View class="flex-row items-center gap-2">
                                <Text class="text-xs font-semibold" style={{ color: "#c7cdd6", width: 14 }}>{label}</Text>
                                <ColorSlider
                                  class="flex-1 h-6 justify-center"
                                  colorSpace="rgb"
                                  channel={channel}
                                  trackClass="h-3 rounded-full"
                                />
                                <ColorField
                                  class="w-16 h-7 rounded-md px-2 text-[#e6e8ec]"
                                  style={{ backgroundColor: "#14161a" }}
                                  colorSpace="rgb"
                                  channel={channel}
                                />
                              </View>
                            ))}
                            <View class="flex-row items-center gap-2">
                              <Text class="text-xs font-semibold" style={{ color: "#c7cdd6", width: 28 }}>Hex</Text>
                              <ColorField
                                class="w-28 h-7 rounded-md px-2 text-[#e6e8ec]"
                                style={{ backgroundColor: "#14161a" }}
                                format="hex"
                              />
                              <Text class="text-xs" style={{ color: "#8b93a1" }}>{taskbarPickerColor()}</Text>
                            </View>
                            <View class="flex-row flex-wrap gap-2">
                              {["#14161A", "#1B1E24", "#2A7A4B", "#1F6B9A", "#8A4B0C", "#5B3EA8", "#A33A3A", "#E6E8EC"].map((c) => (
                                <ColorSwatch
                                  color={c}
                                  class="w-6 h-6 rounded-md border"
                                  style={{ borderColor: "#3a414c" }}
                                  accessibilityLabel={c}
                                  onPress={() => {
                                    taskbarBgInput.set(c);
                                    taskbarField("background", c);
                                  }}
                                />
                              ))}
                            </View>
                          </View>
                        </ColorPicker>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>排序</Text>
                    {[
                      ["pack", "设备顺序"],
                      ["lowest", "电量低→高"],
                      ["highest", "电量高→低"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{ borderColor: taskbarConfig().sort === value ? accent() : "#3a414c", backgroundColor: taskbarConfig().sort === value ? accentSolid() : "transparent" }}
                        onPress={() => taskbarField("sort", value)}
                      >
                        <Text class="text-xs" style={{ color: taskbarConfig().sort === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>锚点</Text>
                    {["tray-left", "taskbar-left", "taskbar-right"].map((value) => (
                      <View
                        class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{ borderColor: taskbarConfig().anchor === value ? accent() : "#3a414c", backgroundColor: taskbarConfig().anchor === value ? accentSolid() : "transparent" }}
                        onPress={() => taskbarField("anchor", value)}
                      >
                        <Text class="text-xs" style={{ color: taskbarConfig().anchor === value ? "#e6e8ec" : "#c7cdd6" }}>{taskbarAnchorLabel(value, taskbarConfig().orientation)}</Text>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>显示任务栏</Text>
                    {(taskbarMonitors().length ? taskbarMonitors() : [{ id: "primary", label: "主显示器" }]).map((m: any) => (
                      <View
                        class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: taskbarMonitorActive(m.id) ? accent() : "#3a414c",
                          backgroundColor: taskbarMonitorActive(m.id) ? accentSolid() : "transparent",
                        }}
                        onPress={() => toggleTaskbarMonitor(m.id)}
                      >
                        <Text class="text-xs" style={{ color: taskbarMonitorActive(m.id) ? "#e6e8ec" : "#c7cdd6" }}>{taskbarMonitorActive(m.id) ? "✓ " : ""}{m.label}</Text>
                      </View>
                    ))}
                    <View
                      class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{ borderColor: "#3a414c" }}
                      onPress={refreshTaskbarMonitors}
                    >
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>刷新显示器</Text>
                    </View>
                  </View>
                  <View class="rounded-lg border p-3 gap-2" style={{ borderColor: "#2a2f37" }}>
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>每显示器独立覆盖（留空/继承则使用全局设置）</Text>
                    {(taskbarMonitors().length ? taskbarMonitors() : [{ id: "primary", label: "主显示器" }]).map((m: any) => (
                      <View class="rounded-md border p-3 gap-2" style={{ borderColor: taskbarMonitorActive(m.id) ? accent() : "#2a2f37" }}>
                        <View class="flex-row items-center justify-between gap-2">
                          <Text class="text-xs font-semibold" style={{ color: "#e6e8ec" }}>{taskbarMonitorActive(m.id) ? "✓ " : ""}{m.label}</Text>
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>配置 ID: {m.id}</Text>
                        </View>
                        <View class="flex-row flex-wrap gap-2 items-center">
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>显示形式</Text>
                          {[["", "继承"], ["text", "纯文字"], ["icon", "图标 + 名称 + 电量"], ["compact", "图标 + 电量（省空间）"]].map(([val, label]) => (
                            <View
                              class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                              style={{
                                borderColor: (monitorOverrideFor(m.id).style || "") === val ? accent() : "#3a414c",
                                backgroundColor: (monitorOverrideFor(m.id).style || "") === val ? accentSolid() : "transparent",
                              }}
                              onPress={() => setMonitorOverride(m.id, "style", val || undefined)}
                            >
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>{label}</Text>
                            </View>
                          ))}
                        </View>
                        <View class="flex-row flex-wrap gap-2 items-center">
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>锚点</Text>
                          {["", "tray-left", "taskbar-left", "taskbar-right"].map((val) => (
                            <View
                              class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                              style={{
                                borderColor: (monitorOverrideFor(m.id).anchor || "") === val ? accent() : "#3a414c",
                                backgroundColor: (monitorOverrideFor(m.id).anchor || "") === val ? accentSolid() : "transparent",
                              }}
                              onPress={() => setMonitorOverride(m.id, "anchor", val || undefined)}
                            >
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>{val === "" ? "继承" : taskbarAnchorLabel(val, m.orientation || taskbarConfig().orientation)}</Text>
                            </View>
                          ))}
                        </View>
                        <View class="flex-row flex-wrap gap-2 items-center">
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>背景</Text>
                          {[["", "继承"], ["auto", "自动"], ["none", "透明"]].map(([val, label]) => (
                            <View
                              class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                              style={{
                                borderColor: (monitorOverrideFor(m.id).background || "") === val ? accent() : "#3a414c",
                                backgroundColor: (monitorOverrideFor(m.id).background || "") === val ? accentSolid() : "transparent",
                              }}
                              onPress={() => setMonitorOverride(m.id, "background", val || undefined)}
                            >
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>{label}</Text>
                            </View>
                          ))}
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>名称对齐</Text>
                          {[["", "继承"], ["left", "靠左"], ["right", "靠右"]].map(([val, label]) => (
                            <View
                              class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                              style={{
                                borderColor: (monitorOverrideFor(m.id).name_align || "") === val ? accent() : "#3a414c",
                                backgroundColor: (monitorOverrideFor(m.id).name_align || "") === val ? accentSolid() : "transparent",
                              }}
                              onPress={() => setMonitorOverride(m.id, "name_align", val || undefined)}
                            >
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>{label}</Text>
                            </View>
                          ))}
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>电量对齐</Text>
                          {[["", "继承"], ["left", "靠左"], ["right", "靠右"]].map(([val, label]) => (
                            <View
                              class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                              style={{
                                borderColor: (monitorOverrideFor(m.id).value_align || "") === val ? accent() : "#3a414c",
                                backgroundColor: (monitorOverrideFor(m.id).value_align || "") === val ? accentSolid() : "transparent",
                              }}
                              onPress={() => setMonitorOverride(m.id, "value_align", val || undefined)}
                            >
                              <Text class="text-xs" style={{ color: "#c7cdd6" }}>{label}</Text>
                            </View>
                          ))}
                        </View>
                        <View class="flex-row flex-wrap gap-2 items-center">
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>{(m.orientation || taskbarConfig().orientation) === "vertical" ? "垂直偏移(px)" : "水平偏移(px)"}</Text>
                          <Input
                            class="w-16 h-8 rounded-md px-2"
                            style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                            value={monitorOverrideFor(m.id).offset_x === undefined ? "" : String(monitorOverrideFor(m.id).offset_x)}
                            placeholder={String(taskbarConfig().offset_x ?? 0)}
                            onChange={(e: any) => { const raw = String(e.value ?? "").trim(); if (raw === "") setMonitorOverride(m.id, "offset_x", undefined); else { const n = Number(raw); if (Number.isFinite(n)) setMonitorOverride(m.id, "offset_x", Math.trunc(n)); } }}
                          />
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>与相邻项间距(px)</Text>
                          <Input
                            class="w-16 h-8 rounded-md px-2"
                            style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                            value={monitorOverrideFor(m.id).anchor_gap === undefined ? "" : String(monitorOverrideFor(m.id).anchor_gap)}
                            placeholder={String(taskbarConfig().anchor_gap ?? 8)}
                            onChange={(e: any) => { const raw = String(e.value ?? "").trim(); if (raw === "") setMonitorOverride(m.id, "anchor_gap", undefined); else { const n = Number(raw); if (Number.isFinite(n)) setMonitorOverride(m.id, "anchor_gap", Math.trunc(n)); } }}
                          />
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>{(m.orientation || taskbarConfig().orientation) === "vertical" ? "每列设备数" : "每行设备数"}</Text>
                          <Input
                            class="w-16 h-8 rounded-md px-2"
                            style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                            value={monitorOverrideFor(m.id).per_line === undefined ? "" : String(monitorOverrideFor(m.id).per_line)}
                            placeholder={String(taskbarConfig().per_line ?? 2)}
                            onChange={(e: any) => { const raw = String(e.value ?? "").trim(); if (raw === "") setMonitorOverride(m.id, "per_line", undefined); else { const n = Number(raw); if (Number.isFinite(n)) setMonitorOverride(m.id, "per_line", Math.trunc(n)); } }}
                          />
                          <Text class="text-xs" style={{ color: "#8b93a1" }}>最多设备</Text>
                          <Input
                            class="w-16 h-8 rounded-md px-2"
                            style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                            value={monitorOverrideFor(m.id).max_devices === undefined ? "" : String(monitorOverrideFor(m.id).max_devices)}
                            placeholder={String(taskbarConfig().max_devices ?? 4)}
                            onChange={(e: any) => { const raw = String(e.value ?? "").trim(); if (raw === "") setMonitorOverride(m.id, "max_devices", undefined); else { const n = Number(raw); if (Number.isFinite(n)) setMonitorOverride(m.id, "max_devices", Math.trunc(n)); } }}
                          />
                        </View>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row flex-wrap gap-3 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>最多设备</Text>
                    <Input
                      class="w-20 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue("max_devices")}
                      onChange={(e: any) => setTaskbarNumberDraft("max_devices", e.value)}
                      onBlur={() => commitTaskbarNumberDraft("max_devices")}
                    />
                    {taskbarNumberResetButton("max_devices")}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>
                      {taskbarConfig().orientation === "vertical" ? "每列设备数" : "每行设备数"}
                    </Text>
                    <Input
                      class="w-16 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue("per_line")}
                      onChange={(e: any) => setTaskbarNumberDraft("per_line", e.value)}
                      onBlur={() => commitTaskbarNumberDraft("per_line")}
                    />
                    {taskbarNumberResetButton("per_line")}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>字体</Text>
                    <Input
                      class="w-44 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={String(taskbarConfig().font_family ?? "Microsoft YaHei")}
                      onChange={(e: any) => taskbarField("font_family", e.value)}
                    />
                    <View
                      class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{ borderColor: "#3a414c" }}
                      onPress={openFontPicker}
                    >
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>选择字体…</Text>
                    </View>
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>字号</Text>
                    <Input
                      class="w-16 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue(taskbarFontUnit() === "px" ? "font_px" : "font_pt")}
                      onChange={(e: any) => setTaskbarNumberDraft(taskbarFontUnit() === "px" ? "font_px" : "font_pt", e.value)}
                      onBlur={() => commitTaskbarNumberDraft(taskbarFontUnit() === "px" ? "font_px" : "font_pt")}
                    />
                    {taskbarNumberResetButton(taskbarFontUnit() === "px" ? "font_px" : "font_pt")}
                    {["pt", "px"].map((unit) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: taskbarFontUnit() === unit ? accent() : "#3a414c",
                          backgroundColor: taskbarFontUnit() === unit ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("font_unit", unit)}
                      >
                        <Text class="text-xs" style={{ color: taskbarFontUnit() === unit ? "#e6e8ec" : "#c7cdd6" }}>{unit}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>
                      {taskbarConfig().orientation === "vertical" ? "垂直偏移(px)" : "水平偏移(px)"}
                    </Text>
                    <Input
                      class="w-24 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue("offset_x")}
                      onChange={(e: any) => setTaskbarNumberDraft("offset_x", e.value)}
                      onBlur={() => commitTaskbarNumberDraft("offset_x")}
                    />
                    {taskbarNumberResetButton("offset_x")}
                  </View>
                  <View
                    class="rounded-md border p-3 gap-2 mt-1"
                    style={{ borderColor: "#2a2f37", backgroundColor: "#16191e" }}
                  >
                    <View class="flex-row items-center justify-between">
                      <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>内容排版与间距（px）</Text>
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{ borderColor: "#3a414c" }}
                        onPress={resetTaskbarSpacingDefaults}
                      >
                        <Text class="text-xs" style={{ color: "#c7cdd6" }}>恢复默认</Text>
                      </View>
                    </View>
                    <View class="flex-row flex-wrap gap-2 items-center">
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>名称对齐</Text>
                      {[
                        ["left", "靠左"],
                        ["right", "靠右"],
                      ].map(([value, label]) => (
                        <View
                          class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                          style={{
                            borderColor: taskbarConfig().name_align === value ? accent() : "#3a414c",
                            backgroundColor: taskbarConfig().name_align === value ? accentSolid() : "transparent",
                          }}
                          onPress={() => taskbarField("name_align", value)}
                        >
                          <Text class="text-xs" style={{ color: taskbarConfig().name_align === value ? accentText() : "#c7cdd6" }}>{label}</Text>
                        </View>
                      ))}
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>电量对齐</Text>
                      {[
                        ["left", "靠左"],
                        ["right", "靠右"],
                      ].map(([value, label]) => (
                        <View
                          class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                          style={{
                            borderColor: taskbarConfig().value_align === value ? accent() : "#3a414c",
                            backgroundColor: taskbarConfig().value_align === value ? accentSolid() : "transparent",
                          }}
                          onPress={() => taskbarField("value_align", value)}
                        >
                          <Text class="text-xs" style={{ color: taskbarConfig().value_align === value ? accentText() : "#c7cdd6" }}>{label}</Text>
                        </View>
                      ))}
                    </View>
                    <View class="flex-row flex-wrap gap-3 items-center">
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>名称与电量间距（默认6）</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("item_gap")}
                        onChange={(e: any) => setTaskbarNumberDraft("item_gap", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("item_gap")}
                      />
                      {taskbarNumberResetButton("item_gap")}
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>设备间距（默认8）</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("device_gap")}
                        onChange={(e: any) => setTaskbarNumberDraft("device_gap", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("device_gap")}
                      />
                      {taskbarNumberResetButton("device_gap")}
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>行间距（默认0）</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("row_gap")}
                        onChange={(e: any) => setTaskbarNumberDraft("row_gap", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("row_gap")}
                      />
                      {taskbarNumberResetButton("row_gap")}
                    </View>
                    <View class="flex-row flex-wrap gap-3 items-center">
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>控件外边距（左/右默认8，上/下默认0）</Text>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>左</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("pad_left")}
                        onChange={(e: any) => setTaskbarNumberDraft("pad_left", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("pad_left")}
                      />
                      {taskbarNumberResetButton("pad_left")}
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>右</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("pad_right")}
                        onChange={(e: any) => setTaskbarNumberDraft("pad_right", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("pad_right")}
                      />
                      {taskbarNumberResetButton("pad_right")}
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>上</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("pad_top")}
                        onChange={(e: any) => setTaskbarNumberDraft("pad_top", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("pad_top")}
                      />
                      {taskbarNumberResetButton("pad_top")}
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>下</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("pad_bottom")}
                        onChange={(e: any) => setTaskbarNumberDraft("pad_bottom", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("pad_bottom")}
                      />
                      {taskbarNumberResetButton("pad_bottom")}
                    </View>
                    <View class="flex-row flex-wrap gap-3 items-center">
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>与相邻项间距（默认8）</Text>
                      <Input
                        class="w-16 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={taskbarNumberDraftValue("anchor_gap")}
                        onChange={(e: any) => setTaskbarNumberDraft("anchor_gap", e.value)}
                        onBlur={() => commitTaskbarNumberDraft("anchor_gap")}
                      />
                      {taskbarNumberResetButton("anchor_gap")}
                    </View>
                  </View>
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>字体快捷</Text>
                    <View
                      class="rounded-md border w-6 h-6 items-center justify-center cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: taskbarHelp() === "font" ? accent() : "#3a414c",
                        backgroundColor: taskbarHelp() === "font" ? accentSolid() : "transparent",
                      }}
                      onPress={() => toggleTaskbarHelp("font")}
                    >
                      <Text class="text-xs font-semibold" style={{ color: taskbarHelp() === "font" ? "#e6e8ec" : "#8b93a1" }}>?</Text>
                    </View>
                    {[
                      ["Microsoft YaHei", "微软雅黑"],
                      ["Microsoft YaHei UI", "微软雅黑 UI"],
                      ["Segoe UI", "Segoe UI"],
                    ].map(([font, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: taskbarConfig().font_family === font ? accent() : "#3a414c",
                          backgroundColor: taskbarConfig().font_family === font ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("font_family", font)}
                      >
                        <Text class="text-xs" style={{ color: taskbarConfig().font_family === font ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  {taskbarHelp() === "font" ? (
                    <View class="rounded-md p-2" style={{ backgroundColor: "#14161a" }}>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>
                        可填系统已安装的字体名；pt 按 DPI 换算（9pt≈96 DPI 下 12px），px 为固定像素（6–32px）。文字渲染的 DirectWrite 实验路径失败会自动回退 GDI；修改后需点击底部「保存任务栏设置」生效。
                      </Text>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>文字渲染</Text>
                    {[
                      ["gdi", "GDI（默认）"],
                      ["dwrite", "DirectWrite 实验"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().font_render || "gdi") === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().font_render || "gdi") === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("font_render", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().font_render || "gdi") === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row items-center gap-2 mt-2">
                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>休眠、断连与保留</Text>
                    <View
                      class="rounded-md border w-6 h-6 items-center justify-center cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: taskbarHelp() === "stale" ? accent() : "#3a414c",
                        backgroundColor: taskbarHelp() === "stale" ? accentSolid() : "transparent",
                      }}
                      onPress={() => toggleTaskbarHelp("stale")}
                    >
                      <Text class="text-xs font-semibold" style={{ color: taskbarHelp() === "stale" ? "#e6e8ec" : "#8b93a1" }}>?</Text>
                    </View>
                  </View>
                  {taskbarHelp() === "stale" ? (
                    <View class="rounded-md p-2" style={{ backgroundColor: "#14161a" }}>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>
                        保留时间 0 表示立即隐藏，默认 300 秒，最长 3600 秒。默认仅对仍连接但暂无新读数的设备保留上次电量；已断开的设备需单独开启「保留到宽限结束」。悬浮提示会显示上次读数距今多久。
                      </Text>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>休眠/无新读数</Text>
                    {[
                      [true, "保留上次电量并变淡"],
                      [false, "保留但正常亮度"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().dim_sleeping ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().dim_sleeping ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("dim_sleeping", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().dim_sleeping ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>已断开</Text>
                    {[
                      [false, "不保留"],
                      [true, "保留到宽限结束"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().keep_disconnected ?? false) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().keep_disconnected ?? false) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("keep_disconnected", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().keep_disconnected ?? false) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>保留(秒)</Text>
                    <Input
                      class="w-20 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue("stale_grace_secs")}
                      onChange={(e: any) => setTaskbarNumberDraft("stale_grace_secs", e.value)}
                      onBlur={() => commitTaskbarNumberDraft("stale_grace_secs")}
                    />
                    {taskbarNumberResetButton("stale_grace_secs")}
                  </View>
                  <View class="flex-row items-center gap-2 mt-2">
                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>提醒与通知</Text>
                    <View
                      class="rounded-md border w-6 h-6 items-center justify-center cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: taskbarHelp() === "alerts" ? accent() : "#3a414c",
                        backgroundColor: taskbarHelp() === "alerts" ? accentSolid() : "transparent",
                      }}
                      onPress={() => toggleTaskbarHelp("alerts")}
                    >
                      <Text class="text-xs font-semibold" style={{ color: taskbarHelp() === "alerts" ? "#e6e8ec" : "#8b93a1" }}>?</Text>
                    </View>
                  </View>
                  {taskbarHelp() === "alerts" ? (
                    <View class="rounded-md p-2" style={{ backgroundColor: "#14161a" }}>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>
                        低电量提醒只在新鲜的 0–100% 读数上触发；一次放电提醒一次，电量比阈值高 10% 以上或重新充电后重新武装。满电通知需要先看到充电中低于 100%，每次充电只触发一次。事件写入 taskbar.log；声音默认关闭。全屏静默会在 Windows 报告全屏、忙碌、演示或锁屏时暂存事件，恢复后补记日志并响一次。系统通知默认关闭，开启后使用托盘气泡。
                      </Text>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>低电量提醒</Text>
                    {[
                      [true, "开启"],
                      [false, "关闭"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().low_battery_alert ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().low_battery_alert ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("low_battery_alert", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().low_battery_alert ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>阈值(5–100%)</Text>
                    <Input
                      class="w-16 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                      value={taskbarNumberDraftValue("low_battery_threshold")}
                      onChange={(e: any) => setTaskbarNumberDraft("low_battery_threshold", e.value)}
                      onBlur={() => commitTaskbarNumberDraft("low_battery_threshold")}
                    />
                    {taskbarNumberResetButton("low_battery_threshold")}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>10%/5% 跟催</Text>
                    {[
                      [true, "开"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().low_battery_followups ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().low_battery_followups ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("low_battery_followups", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().low_battery_followups ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>声音</Text>
                    {[
                      [true, "开"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().low_battery_sound ?? false) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().low_battery_sound ?? false) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("low_battery_sound", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().low_battery_sound ?? false) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>满电通知</Text>
                    {[
                      [true, "开"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().full_charge_alert ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().full_charge_alert ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("full_charge_alert", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().full_charge_alert ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>全屏静默</Text>
                    {[
                      [true, "开"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().quiet_fullscreen ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().quiet_fullscreen ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("quiet_fullscreen", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().quiet_fullscreen ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>全屏游戏隐藏控件</Text>
                    {[
                      [true, "开"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().hide_in_fullscreen ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().hide_in_fullscreen ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("hide_in_fullscreen", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().hide_in_fullscreen ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>系统通知</Text>
                    {[
                      [true, "开（托盘气泡）"],
                      [false, "关"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().toast_notifications ?? false) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().toast_notifications ?? false) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("toast_notifications", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().toast_notifications ?? false) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  <View class="flex-row items-center gap-2 mt-2">
                    <Text class="text-sm font-semibold" style={{ color: "#e6e8ec" }}>历史与使用提示</Text>
                    <View
                      class="rounded-md border w-6 h-6 items-center justify-center cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: taskbarHelp() === "history" ? accent() : "#3a414c",
                        backgroundColor: taskbarHelp() === "history" ? accentSolid() : "transparent",
                      }}
                      onPress={() => toggleTaskbarHelp("history")}
                    >
                      <Text class="text-xs font-semibold" style={{ color: taskbarHelp() === "history" ? "#e6e8ec" : "#8b93a1" }}>?</Text>
                    </View>
                  </View>
                  {taskbarHelp() === "history" ? (
                    <View class="rounded-md p-2" style={{ backgroundColor: "#14161a" }}>
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>
                        历史写入 battery-history.json：每设备最多 30 分钟一个点（充电切换可 60 秒），保留 30 天且不超过 2MB；仅在至少 4 点、跨度至少 2 小时、电量下降至少 3 个百分点时给出保守预计续航，不提供图表或插值。设备图标在左侧设备卡片的「图标…」中按设备单独配置；优先显示当前读数，无新读数时在保留时间内显示上次电量。悬浮显示详情，双击设备打开主窗口并选中。
                      </Text>
                    </View>
                  ) : null}
                  <View class="flex-row flex-wrap gap-2 items-center">
                    <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>历史/预计续航</Text>
                    {[
                      [true, "记录（本地）"],
                      [false, "关闭"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (taskbarConfig().history_enabled ?? true) === value ? accent() : "#3a414c",
                          backgroundColor: (taskbarConfig().history_enabled ?? true) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => taskbarField("history_enabled", value)}
                      >
                        <Text class="text-xs" style={{ color: (taskbarConfig().history_enabled ?? true) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                  <View
                    class="flex-row flex-wrap items-center gap-2 pt-3 border-t"
                    style={{
                      position: "sticky",
                      bottom: 0,
                      zIndex: 10,
                      backgroundColor: "#1b1e24",
                      borderColor: "#2a2f37",
                    }}
                  >
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: "#3a414c",
                        opacity: taskbarDirty() && !taskbarSaving() ? 1 : 0.4,
                      }}
                      onPress={() => {
                        if (taskbarDirty() && !taskbarSaving()) undoTaskbarChanges();
                      }}
                    >
                      <Text class="text-xs" style={{ color: taskbarDirty() && !taskbarSaving() ? "#c7cdd6" : "#8b93a1" }}>
                        撤销修改
                      </Text>
                    </View>
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        backgroundColor: taskbarDirty() && !taskbarSaving() ? accentSolid() : "#2a2f37",
                        borderColor: taskbarDirty() && !taskbarSaving() ? accent() : "#3a414c",
                      }}
                      onPress={() => {
                        if (taskbarDirty() && !taskbarSaving()) saveTaskbarConfig();
                      }}
                    >
                      <Text class="text-xs" style={{ color: taskbarDirty() ? "#e6e8ec" : "#8b93a1" }}>
                        {taskbarSaving() ? "保存中…" : "保存任务栏设置"}
                      </Text>
                    </View>
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{ borderColor: "#3a414c" }}
                      onPress={() => openTaskbarLog()}
                    >
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>打开任务栏日志</Text>
                    </View>
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{ borderColor: "#3a414c" }}
                      onPress={() => openTaskbarDiagnostics()}
                    >
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>生成诊断报告</Text>
                    </View>
                    {taskbarMsg() ? <Text class="text-xs" style={{ color: "#8b93a1" }}>{taskbarMsg()}</Text> : null}
                  </View>
                </View>
              ) : (
                <Text class="text-xs" style={{ color: "#8b93a1" }}>读取任务栏设置…</Text>
              )}
            </View>
            {OVERLAYS_ENABLED ? (
              <View class="rounded-lg border p-3 gap-2 mt-4" style={{ borderColor: "#2a2f37" }}>
                <Text class="text-xs" style={{ color: "#8b93a1" }}>NSH 附加（原版没有）</Text>
                <View class="flex-row flex-wrap gap-2">
                  <View class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90" style={{ borderColor: "#2a2f37" }} onPress={toggleAppviews}>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>显示 / 隐藏 AppView 悬浮窗</Text>
                  </View>
                  <View class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90" style={{ borderColor: "#2a2f37" }} onPress={toggleClickThrough}>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>AppView 点击穿透：{clickThrough() ? "开" : "关"}</Text>
                  </View>
                  <View class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90" style={{ borderColor: "#2a2f37" }} onPress={resetAppviews}>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>重置 AppView 位置</Text>
                  </View>
                  <View class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90" style={{ borderColor: "#2a2f37" }} onPress={openLayout}>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>编辑 AppView 布局</Text>
                  </View>
                  <View class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90" style={{ borderColor: "#2a2f37" }} onPress={toggleChdlOverlay}>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>显示 / 隐藏 CHDL overlay</Text>
                  </View>
                </View>
              </View>
            ) : null}
          </View>
          </Scroll>
        ) : view() === "layout" ? (
          <View class="flex-1 gap-3">
            <Text class="text-white text-2xl font-semibold">AppView 布局</Text>
            <Text class="text-white/50 text-xs">
              按设备包设置悬浮窗的位置和尺寸（像素）；应用后写入 nsh-overlays.json，重启后恢复。
            </Text>
            {layoutBounds().length === 0 ? (
              <Text class="text-white/50 text-sm">还没有启动 AppView 悬浮窗。</Text>
            ) : null}
            <Scroll class="flex-1 mt-2">
              <View class="gap-2">
                {layoutBounds().map((b: any) => (
                  <View class="rounded-xl bg-neutral-900 p-3 gap-2 border border-white/10">
                    <Text class="text-white text-base font-medium">{b.name}</Text>
                    <Text class="text-white/40 text-xs">{b.pack}</Text>
                    <View class="flex-row gap-2 items-end">
                      {["x", "y", "w", "h"].map((f: string) => (
                        <View class="gap-1">
                          <Text class="text-white/50 text-xs">{f.toUpperCase()}</Text>
                          <Input
                            class="w-24 h-9 rounded-md bg-white/10 px-2 text-white"
                            value={String(b[f])}
                            onChange={(e: any) => editBound(b.pack, f, e.value)}
                          />
                        </View>
                      ))}
                      <View
                        class="rounded-lg px-4 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{ backgroundColor: accentSolid() }}
                        onPress={() => applyBound(b)}
                      >
                        <Text class="text-white text-sm">应用</Text>
                      </View>
                    </View>
                  </View>
                ))}
              </View>
            </Scroll>
            <Text class="text-amber-400 text-xs">{layoutMsg()}</Text>
            <View class="flex-row gap-2">
              <View class="rounded-lg bg-white/10 px-4 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={refreshBounds}>
                <Text class="text-white text-sm">刷新</Text>
              </View>
              <View class="rounded-lg bg-white/10 px-4 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={resetAppviews}>
                <Text class="text-white text-sm">重置位置</Text>
              </View>
              <View class="rounded-lg bg-white/10 px-4 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={() => view.set("devices")}>
                <Text class="text-white text-sm">返回</Text>
              </View>
            </View>
          </View>
        ) : view() === "overlay" ? (
          <View class="flex-1 gap-3">
            <Text class="text-white text-base font-semibold">悬浮窗编辑器</Text>
            <Text class="text-white/50 text-xs">
              从设备包片区里添加；编辑 X/Y/W/H 后保存 overlay.toml。
            </Text>
            {overlayLayout() ? (
              <Scroll class="flex-1 mt-2">
                <View class="gap-3">
                  <View class="rounded-xl bg-neutral-900 p-3 gap-2 border border-white/10">
                    <Text class="text-white text-base font-medium">窗口</Text>
                    <View class="flex-row flex-wrap gap-2 items-end">
                      {["x", "y", "width", "height", "opacity"].map((f: string) => (
                        <View class="gap-1">
                          <Text class="text-white/50 text-xs">{f}</Text>
                          <Input
                            class="w-24 h-9 rounded-md bg-white/10 px-2 text-white"
                            value={String(overlayLayout().window[f])}
                            onChange={(e: any) => overlayWindow(f, Number(e.value))}
                          />
                        </View>
                      ))}
                      <View
                        class="rounded-lg bg-white/10 px-3 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30"
                        onPress={() => overlayWindow("topmost", !overlayLayout().window.topmost)}
                      >
                        <Text class="text-white text-sm">
                          置顶：{overlayLayout().window.topmost ? "开" : "关"}
                        </Text>
                      </View>
                      <View
                        class="rounded-lg bg-white/10 px-3 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30"
                        onPress={() => overlayWindow("interactive", !overlayLayout().window.interactive)}
                      >
                        <Text class="text-white text-sm">
                          交互：{overlayLayout().window.interactive ? "开" : "关"}
                        </Text>
                      </View>
                    </View>
                  </View>
                  <View class="rounded-xl bg-neutral-900 p-3 gap-2 border border-white/10">
                    <Text class="text-white text-base font-medium">片区 catalog</Text>
                    {overlayCatalog().length === 0 ? (
                      <Text class="text-white/50 text-xs">没有设备包声明 [ui.overlay.*] 片区。</Text>
                    ) : (
                      <View class="flex-row flex-wrap gap-2">
                        {overlayCatalog().map((spec: any) => (
                          <View class="rounded-lg bg-white/10 px-3 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={() => overlayAddRegion(spec)}>
                            <Text class="text-white text-sm">+ {spec.name}</Text>
                          </View>
                        ))}
                      </View>
                    )}
                  </View>
                  {(overlayLayout().regions || []).map((inst: any) => (
                    <View class="rounded-xl bg-neutral-900 p-3 gap-2 border border-white/10">
                      <View class="flex-row items-center justify-between">
                        <Text class="text-white text-base font-medium">{overlayRegionName(inst)}</Text>
                        <View class="rounded-md bg-white/10 px-3 py-1" onPress={() => overlayRemoveRegion(inst.id)}>
                          <Text class="text-white/70 text-xs">删除</Text>
                        </View>
                      </View>
                      <Text class="text-white/40 text-xs">{inst.id} · {inst.pack}::{inst.region}</Text>
                      <View class="flex-row gap-2 items-end">
                        {["x", "y", "w", "h"].map((f: string, i: number) => (
                          <View class="gap-1">
                            <Text class="text-white/50 text-xs">{f.toUpperCase()}</Text>
                            <Input
                              class="w-24 h-9 rounded-md bg-white/10 px-2 text-white"
                              value={String(inst.rect[i])}
                              onChange={(e: any) => overlayEditRect(inst.id, i, e.value)}
                            />
                          </View>
                        ))}
                      </View>
                    </View>
                  ))}
                </View>
              </Scroll>
            ) : null}
            <Text class="text-amber-400 text-xs">{overlayMsg()}</Text>
            <View class="flex-row gap-2">
              <View
                class="rounded-lg px-4 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ backgroundColor: accentSolid() }}
                onPress={saveOverlayLayout}
              >
                <Text class="text-white text-sm">保存 overlay.toml</Text>
              </View>
              <View class="rounded-lg bg-white/10 px-4 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={openOverlayEditor}>
                <Text class="text-white text-sm">重新读取</Text>
              </View>
              <View class="rounded-lg bg-white/10 px-4 py-2 cursor-pointer hover:bg-white/20 active:bg-white/30" onPress={() => view.set("devices")}>
                <Text class="text-white text-sm">返回</Text>
              </View>
            </View>
          </View>
        ) : packs().length === 0 ? (
          <View class="flex-1 items-center justify-center gap-3">
            <Text class="text-xl font-semibold" style={{ color: "#e6e8ec" }}>还没有安装设备包</Text>
            <Text class="text-sm" style={{ color: "#8b93a1", maxWidth: 560, textAlign: "center" }}>
              CrossHid 本身不内置任何鼠标或键盘型号。设备支持由独立的设备包提供：点击下面按钮从 GitHub Releases 一键安装官方设备包，或者选择下载好的运行时 ZIP 导入。
            </Text>
            <View class="flex-row flex-wrap gap-2 items-center justify-center">
              <View
                class="rounded-lg px-5 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ backgroundColor: packManagerBusy() || restarting() ? "rgba(255,255,255,0.05)" : accentSolid() }}
                onPress={() => { if (!packManagerBusy() && !restarting()) installOfficialPacks(); }}
              >
                <Text class="text-sm" style={{ color: "#e6e8ec" }}>{packManagerBusy() ? "处理中…" : "安装 / 更新官方设备包"}</Text>
              </View>
              <View
                class="rounded-lg border px-5 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20"
                style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37", opacity: packManagerBusy() || restarting() ? 0.5 : 1 }}
                onPress={() => { if (!packManagerBusy() && !restarting()) importPackZip(); }}
              >
                <Text class="text-sm" style={{ color: "#e6e8ec" }}>导入 ZIP…</Text>
              </View>
              <View
                class="rounded-lg border px-5 py-2 cursor-pointer hover:bg-white/10 active:bg-white/20"
                style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}
                onPress={openOfficialReleases}
              >
                <Text class="text-sm" style={{ color: "#e6e8ec" }}>打开发布页</Text>
              </View>
            </View>
            {packManagerMsg() ? (
              <Text class="text-xs" style={{ color: /失败|错误|无法|拒绝|不匹配|不支持/.test(packManagerMsg()) ? "#d95555" : "#8b93a1", maxWidth: 600, textAlign: "center" }}>
                {packManagerMsg()}
              </Text>
            ) : null}
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              官方设备包来自 GitHub Releases（cpf23333/crosshid-devices）。ZIP 导入仅限你信任的来源，官方包与本地导入包会分别标记来源；安装完成后会自动重新加载设备包。
            </Text>
          </View>
        ) : selectedPack() && selectedPack().hasUi && selectedPack().uiMode !== "generic" ? (
          <View class="flex-1">
            {deviceConnection() && deviceConnection().state !== "connected" ? (
              <View class="rounded-lg border px-4 py-2 mb-2" style={{ backgroundColor: "#3a2a10", borderColor: "#b7791f" }}>
                <Text class="text-xs font-semibold" style={{ color: "#f6c177" }}>
                  {deviceConnection().state === "wrong_bus"
                    ? "当前连接方式不支持配置，请切换到设备包支持的连接模式。"
                    : "设备未连接，请检查数据线 / 接收器 / 蓝牙连接后重试。"}
                </Text>
              </View>
            ) : null}
            {deviceOrigin() ? (
              <WebView
                ref={(r: any) => {
                  webRef = r;
                }}
                class="flex-1"
                html={injectDeviceTheme(deviceHtml(), themeAccent())}
                baseUrl={deviceBaseUrl()}
                allowOrigin={deviceOrigin()}
                injectedJavaScriptBeforeContentLoaded={deviceShim()}
                onLoad={() => {
                  lastConnectionKey = "";
                  void refreshDeviceConnection(true);
                }}
                onMessage={(e: any) => onWebMessage(e.data)}
              />
            ) : (
              <WebView
                ref={(r: any) => {
                  webRef = r;
                }}
                class="flex-1"
                html={injectDeviceTheme(deviceHtml(), themeAccent())}
                injectedJavaScriptBeforeContentLoaded={deviceShim()}
                onLoad={() => {
                  lastConnectionKey = "";
                  void refreshDeviceConnection(true);
                }}
                onMessage={(e: any) => onWebMessage(e.data)}
              />
            )}
          </View>
        ) : selectedPack() ? (
          <View class="flex-1 gap-2">
            <View class="gap-1">
              <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>{deviceDisplayName(selectedPack())}</Text>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                {selectedPack().readable ? "可回读：显示实时值" : "只写设备：显示上次设置值"}
              </Text>
            </View>
            <Scroll class="flex-1">
              <View class="flex-row flex-wrap gap-3">
                {caps().map((cap: any) => (
                  <View class="w-[310px] rounded-xl bg-neutral-900 p-4 gap-2 border border-white/10">
                    <View class="flex-row items-center justify-between">
                      <Text class="text-white text-base font-medium">{cap.name}</Text>
                      <Text class="text-white/40 text-xs">
                        {cap.kind}
                        {cap.unit ? " · " + cap.unit : ""}
                      </Text>
                    </View>

                    {cap.kind !== "listen" && cap.choices.length > 0 ? (
                      <View class="flex-row flex-wrap gap-2">
                        {cap.choices.map((ch: any) => (
                          <View
                            class="rounded-md px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                            style={{
                              backgroundColor:
                                capValue(cap) === ch.value ? accentSolid() : "rgba(255,255,255,0.08)",
                            }}
                            onPress={() => applyChoice(cap, ch.value)}
                          >
                            <Text class="text-white text-sm">{ch.label}</Text>
                          </View>
                        ))}
                      </View>
                    ) : cap.kind === "listen" ? (
                      <Text class="text-2xl font-semibold" style={{ color: accent() }}>
                        {capValue(cap) === null || capValue(cap) === undefined
                          ? "—"
                          : cap.choices.length > 0
                            ? (cap.choices.find(
                                (ch: any) => Number(ch.value) === Number(capValue(cap)),
                              )?.label ?? `${capValue(cap)}${cap.unit || ""}`)
                            : `${capValue(cap)}${cap.unit || ""}`}
                      </Text>
                    ) : cap.min !== null && cap.max !== null ? (
                      <View class="flex-row items-center gap-2">
                        <View
                          class="rounded-md bg-white/10 px-3 py-1 active:bg-white/20 cursor-pointer hover:brightness-110"
                          onPress={() => applyNumber(cap, (capValue(cap) ?? cap.min) - stepOf(cap))}
                        >
                          <Text class="text-white text-sm">−</Text>
                        </View>
                        <Text class="text-white text-lg font-semibold">
                          {capValue(cap) === null ? "—" : capValue(cap)}
                        </Text>
                        <View
                          class="rounded-md bg-white/10 px-3 py-1 active:bg-white/20 cursor-pointer hover:brightness-110"
                          onPress={() => applyNumber(cap, (capValue(cap) ?? cap.min) + stepOf(cap))}
                        >
                          <Text class="text-white text-sm">+</Text>
                        </View>
                        <Text class="text-white/40 text-xs">
                          {cap.min} – {cap.max}
                        </Text>
                      </View>
                    ) : (
                      <View class="flex-row items-center gap-2">
                        <View
                          class="rounded-md px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                          style={{ backgroundColor: accentSolid() }}
                          onPress={() => applyAction(cap)}
                        >
                          <Text class="text-sm" style={{ color: "#e6e8ec" }}>执行</Text>
                        </View>
                        {capValue(cap) !== null && capValue(cap) !== undefined ? (
                          <Text class="text-white/50 text-xs">{capValue(cap)}</Text>
                        ) : null}
                      </View>
                    )}
                  </View>
                ))}
              </View>
            </Scroll>
          </View>
        ) : (
          <Text class="text-sm" style={{ color: "#8b93a1" }}>从左侧选择一个设备</Text>
        )}
      </View>
        </ResizablePanel>
      </ResizablePanelGroup>
      <View class="px-5 py-2 border-t" style={{ borderColor: "#2a2f37" }}>
        <Text
          class="text-xs"
          style={{ color: /失败|错误|不支持|无法|缺少|拒绝|超出|不存在/.test(status()) ? "#d95555" : "#8b93a1" }}
        >
          {status()}
        </Text>
      </View>
      {iconEditorPack() ? (
        <View
          class="items-center justify-center"
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.55)",
          }}
        >
          <View
            class="w-[480px] rounded-xl border p-4 gap-3"
            style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}
          >
            <View class="flex-row items-center justify-between">
              <View class="gap-1">
                <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>
                  设备显示与提醒 · {iconEditorDevice() ? deviceDisplayName(iconEditorDevice()) : iconEditorPack()}
                </Text>
                {iconEditorDevice() ? (
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>
                    {iconEditorDevice().vendor} {iconEditorDevice().model}
                  </Text>
                ) : null}
              </View>
              <View
                class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ borderColor: "#3a414c" }}
                onPress={closeIconEditor}
              >
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>关闭</Text>
              </View>
            </View>
            {iconEditorDevice() ? (
              <View class="gap-2">
                <View class="rounded-md border p-2 gap-2" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
                  <View class="flex-row flex-wrap gap-1 items-center">
                    {deviceFeatureTags(iconEditorDevice()).map((tag: string) => (
                      <View
                        class="rounded-md border px-2 py-0.5"
                        style={{ backgroundColor: "#1b1e24", borderColor: "#3a414c" }}
                      >
                        <Text class="text-xs" style={{ color: "#c7cdd6" }}>{tag}</Text>
                      </View>
                    ))}
                  </View>
                  {(iconEditorDevice().capabilityNames || []).length > 0 ? (
                    <View class="flex-row flex-wrap gap-1 items-center">
                      <Text class="text-xs" style={{ color: "#8b93a1" }}>支持功能</Text>
                      {(iconEditorDevice().capabilityNames || []).map((name: string) => (
                        <View
                          class="rounded-md border px-2 py-0.5"
                          style={{ backgroundColor: "#22262e", borderColor: "#3a414c" }}
                        >
                          <Text class="text-xs" style={{ color: "#c7cdd6" }}>{name}</Text>
                        </View>
                      ))}
                    </View>
                  ) : null}
                  <View class="gap-1">
                    <View class="flex-row flex-wrap gap-2 items-center">
                      <Text class="text-xs font-semibold" style={{ color: "#c7cdd6" }}>设备名称</Text>
                      <Input
                        class="w-64 h-8 rounded-md px-2"
                        style={{ backgroundColor: "#1b1e24", color: "#e6e8ec" }}
                        value={String(deviceOverrideFor(iconEditorPack()).name || "")}
                        onChange={(e: any) => setDeviceOverride(iconEditorPack(), { name: e.value })}
                      />
                    </View>
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>
                      全局别名（自动保存）：设备列表、主界面、托盘、任务栏和通知统一使用；留空使用设备包名称（最多 40 字）
                    </Text>
                  </View>
                </View>
                <View class="flex-row flex-wrap gap-2 items-center">
                  {[
                    ["mouse", "鼠标"],
                    ["keyboard", "键盘"],
                    ["gamepad", "手柄"],
                    ["headset", "耳机"],
                    ["default", "通用默认"],
                  ].map(([value, label]) => (
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: effectiveIconMode() === value ? accent() : "#3a414c",
                        backgroundColor: effectiveIconMode() === value ? accentSolid() : "transparent",
                      }}
                      onPress={() => {
                        const dev = iconEditorDevice();
                        const declared = String(dev?.deviceType || "") === value;
                        if (declared && !dev?.packIcon) {
                          clearIconOverride(iconEditorPack());
                          taskbarMsg.set("已恢复跟随设备（自动）");
                        } else {
                          setIconOverride(iconEditorPack(), { mode: value, path: "" });
                          taskbarMsg.set("正在自动保存图标设置…");
                        }
                      }}
                    >
                      <View class="flex-row items-center gap-1">
                        {iconChoices()[value] ? (
                          <Image class="w-4 h-4" src={iconChoices()[value]} />
                        ) : null}
                        <Text class="text-xs" style={{ color: effectiveIconMode() === value ? "#e6e8ec" : "#c7cdd6" }}>
                          {label}
                          {value !== "auto" &&
                          value !== "default" &&
                          String(iconEditorDevice()?.deviceType || "") === value
                            ? " · 设备包指定"
                            : ""}
                        </Text>
                      </View>
                    </View>
                  ))}
                  {iconChoices().pack ? (
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{
                        borderColor: effectiveIconMode() === "__pack_icon" ? accent() : "#3a414c",
                        backgroundColor: effectiveIconMode() === "__pack_icon" ? accentSolid() : "transparent",
                      }}
                      onPress={() => {
                        clearIconOverride(iconEditorPack());
                        taskbarMsg.set("已跟随设备包图标");
                      }}
                    >
                      <View class="flex-row items-center gap-1">
                        <Image class="w-4 h-4" src={iconChoices().pack} />
                        <Text class="text-xs" style={{ color: effectiveIconMode() === "__pack_icon" ? "#e6e8ec" : "#c7cdd6" }}>设备包图标</Text>
                      </View>
                    </View>
                  ) : null}
                  <View
                    class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                    style={{
                      borderColor: effectiveIconMode() === "custom" ? accent() : "#3a414c",
                      backgroundColor: effectiveIconMode() === "custom" ? accentSolid() : "transparent",
                    }}
                    onPress={() => chooseTaskbarIcon(iconEditorPack())}
                  >
                    <View class="flex-row items-center gap-1">
                      {iconOverrideFor(iconEditorPack()).mode === "custom" && iconPreviews()[iconEditorPack()] ? (
                        <Image class="w-4 h-4" src={iconPreviews()[iconEditorPack()]} />
                      ) : null}
                      <Text class="text-xs" style={{ color: effectiveIconMode() === "custom" ? "#e6e8ec" : "#c7cdd6" }}>自定义图片…</Text>
                    </View>
                  </View>
                  {iconOverrideFor(iconEditorPack()).mode !== "auto" &&
                  !iconEditorDevice()?.packIcon &&
                  !["mouse", "keyboard", "gamepad", "headset", "default"].includes(
                    String(iconEditorDevice()?.deviceType || ""),
                  ) ? (
                    <View
                      class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                      style={{ borderColor: "#3a414c" }}
                      onPress={() => {
                        clearIconOverride(iconEditorPack());
                        taskbarMsg.set("已恢复跟随设备（自动）");
                      }}
                    >
                      <Text class="text-xs" style={{ color: "#c7cdd6" }}>恢复跟随设备（自动）</Text>
                    </View>
                  ) : null}
                </View>
                {iconOverrideFor(iconEditorPack()).mode === "custom" && iconOverrideFor(iconEditorPack()).path ? (
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>
                    当前图片：{iconOverrideFor(iconEditorPack()).path}
                  </Text>
                ) : null}
                <View class="rounded-lg border p-2 gap-2" style={{ borderColor: "#2a2f37" }}>
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>任务栏显示与提醒（自动保存）</Text>
                  <View class="flex-row flex-wrap gap-2 items-center">
                    {[
                      [false, "任务栏显示"],
                      [true, "任务栏隐藏"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (deviceOverrideFor(iconEditorPack()).hidden ?? false) === value ? accent() : "#3a414c",
                          backgroundColor: (deviceOverrideFor(iconEditorPack()).hidden ?? false) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => setDeviceOverride(iconEditorPack(), { hidden: value })}
                      >
                        <Text class="text-xs" style={{ color: (deviceOverrideFor(iconEditorPack()).hidden ?? false) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>提醒阈值(5–100%)</Text>
                    <Input
                      class="w-16 h-8 rounded-md px-2"
                      style={{ backgroundColor: "#14161a", color: "#e6e8ec" }}
                      value={String(deviceOverrideFor(iconEditorPack()).alert_threshold ?? "")}
                      onChange={(e: any) => {
                        const raw = String(e.value ?? "").trim();
                        if (raw === "") {
                          setDeviceOverride(iconEditorPack(), { alert_threshold: null });
                        } else {
                          const n = Number(raw);
                          if (Number.isFinite(n)) setDeviceOverride(iconEditorPack(), { alert_threshold: Math.trunc(n) });
                        }
                      }}
                    />
                    <Text class="text-xs" style={{ color: "#8b93a1" }}>留空跟随全局</Text>
                    {[
                      [false, "允许提醒"],
                      [true, "禁用提醒"],
                    ].map(([value, label]) => (
                      <View
                        class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                        style={{
                          borderColor: (deviceOverrideFor(iconEditorPack()).alerts_disabled ?? false) === value ? accent() : "#3a414c",
                          backgroundColor: (deviceOverrideFor(iconEditorPack()).alerts_disabled ?? false) === value ? accentSolid() : "transparent",
                        }}
                        onPress={() => setDeviceOverride(iconEditorPack(), { alerts_disabled: value })}
                      >
                        <Text class="text-xs" style={{ color: (deviceOverrideFor(iconEditorPack()).alerts_disabled ?? false) === value ? "#e6e8ec" : "#c7cdd6" }}>{label}</Text>
                      </View>
                    ))}
                  </View>
                </View>
                {taskbarMsg() ? <Text class="text-xs" style={{ color: "#8b93a1" }}>{taskbarMsg()}</Text> : null}
              </View>
            ) : (
              <Text class="text-xs" style={{ color: "#d95555" }}>未找到设备包</Text>
            )}
          </View>
        </View>
      ) : null}
      {fontPickerOpen() ? (
        <View
          class="items-center justify-center"
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.55)",
          }}
        >
          <View
            class="w-[560px] rounded-xl border p-4 gap-3"
            style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}
          >
            <View class="flex-row items-center justify-between">
              <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>选择已安装字体</Text>
              <View
                class="rounded-md border px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ borderColor: "#3a414c" }}
                onPress={() => fontPickerOpen.set(false)}
              >
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>关闭</Text>
              </View>
            </View>
            <View class="rounded-lg border p-3 gap-1" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37" }}>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                预览 · {taskbarConfig()?.font_family || "Microsoft YaHei"} ·{" "}
                {taskbarFontUnit() === "px"
                  ? String(taskbarConfig()?.font_px ?? 12) + "px"
                  : String(taskbarConfig()?.font_pt ?? 9) + "pt"}
              </Text>
              <Text
                style={{
                  color: "#e6e8ec",
                  fontFamily: taskbarConfig()?.font_family || "Microsoft YaHei",
                  fontSize: taskbarFontUnit() === "px"
                    ? Math.max(14, taskbarConfig()?.font_px ?? 12)
                    : Math.max(14, Math.round((taskbarConfig()?.font_pt ?? 9) * 4 / 3)),
                }}
              >
                T88 93%  VT9 PRO 54%
              </Text>
            </View>
            <Input
              class="h-8 rounded-md px-2"
              style={{ backgroundColor: "#14161a", color: "#e6e8ec" }}
              value={fontQuery()}
              onChange={(e: any) => fontQuery.set(e.value)}
            />
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              {fontsLoading()
                ? "正在读取已安装字体…"
                : `已安装字体 ${installedFonts().length} 个 · 匹配 ${filteredFonts().length} 个`}
            </Text>
            {fontsMsg() ? <Text class="text-xs" style={{ color: "#d95555" }}>{fontsMsg()}</Text> : null}
            <Scroll class="h-[330px]">
              <View class="gap-1">
                {filteredFonts().map((name) => (
                  <View
                    class="flex-row items-center justify-between rounded-md px-2 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                    style={{
                      backgroundColor: taskbarConfig()?.font_family === name ? accentSolid() : "transparent",
                    }}
                    onPress={() => taskbarField("font_family", name)}
                  >
                    <Text
                      class="text-sm"
                      style={{
                        color: taskbarConfig()?.font_family === name ? "#e6e8ec" : "#c7cdd6",
                        fontFamily: name,
                      }}
                    >
                      {name}
                    </Text>
                    {taskbarConfig()?.font_family === name ? (
                      <Text class="text-xs" style={{ color: "#e6e8ec" }}>当前</Text>
                    ) : null}
                  </View>
                ))}
                {!fontsLoading() && filteredFonts().length === 0 ? (
                  <Text class="text-xs" style={{ color: "#8b93a1" }}>没有匹配的字体</Text>
                ) : null}
              </View>
            </Scroll>
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              选择只修改草稿，返回设置页后点击「保存任务栏设置」才生效。
            </Text>
          </View>
        </View>
      ) : null}
      {preparedZip() ? (
        <View
          class="items-center justify-center"
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
            zIndex: 110,
            backgroundColor: "rgba(0,0,0,0.80)",
          }}
        >
          <View
            class="w-[560px] rounded-xl border p-5 gap-3"
            style={{ backgroundColor: "#1b1e24", borderColor: "#b7791f" }}
          >
            <Text class="text-lg font-semibold" style={{ color: "#f6c177" }}>
              导入前确认：是否信任此设备包？
            </Text>
            <Text class="text-sm" style={{ color: "#e6e8ec" }}>
              ZIP 已解析并通过格式校验，尚未安装，也不会重载设备包。
            </Text>
            <View class="gap-1 rounded-lg p-3" style={{ backgroundColor: "#14161a", borderColor: "#2a2f37", borderWidth: 1 }}>
              {preparedZip().packs.map((p: any) => (
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>
                  {p.name}（{p.id}）{p.oldVersion ? "：更新 " + p.oldVersion + " → " + p.version : " v" + p.version}
                </Text>
              ))}
            </View>
            <Text class="text-sm" style={{ color: "#f6c177" }}>
              来源：本地 ZIP（第三方来源） · 未经 CrossHid 官方审核
            </Text>
            <Text class="text-xs" style={{ color: "#c7cdd6" }}>
              第三方设备包可以显示自定义界面，并调用设备声明的配置能力（包括写入设备）。只在你信任此设备包来源时继续。
            </Text>
            <View class="gap-2">
              <Text class="text-xs font-semibold" style={{ color: "#8b93a1" }}>信任范围</Text>
              <View class="flex-row flex-wrap gap-2">
                <View
                  class="rounded-md border px-3 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{
                    borderColor: !zipTrustAlways() ? accent() : "#3a414c",
                    backgroundColor: !zipTrustAlways() ? accentSolid() : "transparent",
                  }}
                  onPress={() => { if (!zipTrustBusy()) zipTrustAlways.set(false); }}
                >
                  <Text class="text-xs" style={{ color: "#e6e8ec" }}>仅信任此版本</Text>
                </View>
                <View
                  class="rounded-md border px-3 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{
                    borderColor: zipTrustAlways() ? accent() : "#3a414c",
                    backgroundColor: zipTrustAlways() ? accentSolid() : "transparent",
                  }}
                  onPress={() => { if (!zipTrustBusy()) zipTrustAlways.set(true); }}
                >
                  <Text class="text-xs" style={{ color: "#e6e8ec" }}>开发模式：始终信任此设备包 ID</Text>
                </View>
              </View>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                仅信任此版本会在设备包内容变化后重新确认；开发模式跳过版本变化后的确认，但不会增加或减少设备能力。确认后才安装并重新加载设备包，可在设置页撤销信任。
              </Text>
            </View>
            <View class="flex-row justify-end gap-2">
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ borderColor: "#3a414c", opacity: zipTrustBusy() ? 0.5 : 1 }}
                onPress={() => { if (!zipTrustBusy()) cancelPreparedZip(); }}
              >
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>取消导入</Text>
              </View>
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ backgroundColor: "#8a4b0c", borderColor: "#f6c177", opacity: zipTrustBusy() ? 0.5 : 1 }}
                onPress={() => { if (!zipTrustBusy()) confirmPreparedZip(); }}
              >
                <Text class="text-xs" style={{ color: "#fff7e6" }}>{zipTrustBusy() ? "正在安装…" : "我信任此设备包，安装并重新加载"}</Text>
              </View>
            </View>
          </View>
        </View>
      ) : null}
      {trustPrompt() ? (
        <View
          class="items-center justify-center"
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
            zIndex: 100,
            backgroundColor: "rgba(0,0,0,0.78)",
          }}
        >
          <View
            class="w-[540px] rounded-xl border p-5 gap-3"
            style={{ backgroundColor: "#1b1e24", borderColor: "#b7791f" }}
          >
            <Text class="text-lg font-semibold" style={{ color: "#f6c177" }}>
              此设备包不是通过官方源安装的
            </Text>
            <Text class="text-sm" style={{ color: "#e6e8ec" }}>
              设备包：{trustPrompt().name || trustPrompt().id}（{trustPrompt().id}）
            </Text>
            <Text class="text-sm" style={{ color: "#e6e8ec" }}>
              来源：{packSourceLabel(trustPrompt().source)}
            </Text>
            <Text class="text-sm" style={{ color: "#f6c177" }}>
              状态：未经 CrossHid 官方审核
            </Text>
            <Text class="text-xs" style={{ color: "#c7cdd6" }}>
              第三方设备包可以显示自定义界面，并调用该设备声明的配置能力（包括写入设备）。只在你信任此设备包来源时继续。
            </Text>
            <View class="gap-2">
              <Text class="text-xs font-semibold" style={{ color: "#8b93a1" }}>信任范围</Text>
              <View class="flex-row flex-wrap gap-2">
                <View
                  class="rounded-md border px-3 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{
                    borderColor: !trustAlways() ? accent() : "#3a414c",
                    backgroundColor: !trustAlways() ? accentSolid() : "transparent",
                  }}
                  onPress={() => trustAlways.set(false)}
                >
                  <Text class="text-xs" style={{ color: "#e6e8ec" }}>仅信任此版本</Text>
                </View>
                <View
                  class="rounded-md border px-3 py-2 cursor-pointer hover:brightness-110 active:brightness-90"
                  style={{
                    borderColor: trustAlways() ? accent() : "#3a414c",
                    backgroundColor: trustAlways() ? accentSolid() : "transparent",
                  }}
                  onPress={() => trustAlways.set(true)}
                >
                  <Text class="text-xs" style={{ color: "#e6e8ec" }}>开发模式：始终信任此设备包 ID</Text>
                </View>
              </View>
              <Text class="text-xs" style={{ color: "#8b93a1" }}>
                仅信任此版本会在设备包内容变化后重新确认；开发模式跳过版本变化后的确认，但不会增加或减少设备能力。可在设置页撤销信任。
              </Text>
            </View>
            <View class="flex-row justify-end gap-2">
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ borderColor: "#3a414c" }}
                onPress={() => trustPrompt.set(null)}
              >
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>取消</Text>
              </View>
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ backgroundColor: "#8a4b0c", borderColor: "#f6c177" }}
                onPress={confirmTrustPack}
              >
                <Text class="text-xs" style={{ color: "#fff7e6" }}>我信任此设备包，继续</Text>
              </View>
            </View>
          </View>
        </View>
      ) : null}
      {unsavedPrompt() ? (
        <View
          class="items-center justify-center"
          style={{
            position: "absolute",
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
            backgroundColor: "rgba(0,0,0,0.55)",
          }}
        >
          <View
            class="w-[440px] rounded-xl border p-4 gap-3"
            style={{ backgroundColor: "#1b1e24", borderColor: "#2a2f37" }}
          >
            <Text class="text-base font-semibold" style={{ color: "#e6e8ec" }}>放弃未保存的修改？</Text>
            <Text class="text-xs" style={{ color: "#8b93a1" }}>
              任务栏设置还有未保存的修改。返回设备列表将放弃这些修改。
            </Text>
            <View class="flex-row justify-end gap-2">
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ borderColor: "#3a414c" }}
                onPress={() => unsavedPrompt.set(false)}
              >
                <Text class="text-xs" style={{ color: "#c7cdd6" }}>继续编辑</Text>
              </View>
              <View
                class="rounded-md border px-3 py-1 cursor-pointer hover:brightness-110 active:brightness-90"
                style={{ backgroundColor: accentSolid(), borderColor: accent() }}
                onPress={() => discardTaskbarDraft()}
              >
                <Text class="text-xs" style={{ color: "#e6e8ec" }}>放弃修改并返回</Text>
              </View>
            </View>
          </View>
        </View>
      ) : null}
    </View>
  );
}

// 官方 examples/tray 风格：根组件返回显式 <Window>，而不是依赖 run_app 的隐式首窗口。
function Root() {
  return (
    <Window
      id="main"
      title="CrossHid"
      defaultSize={{ width: 980, height: 680 }}
      closeOnPress={false}
    >
      <App />
    </Window>
  );
}

mount(Root);
