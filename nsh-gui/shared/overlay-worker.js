// 悬浮窗 Worker（module worker）：零 import 实例化设备包 wasm，
// 把 events 写进 guest 内存 → render → 回传 display list / actions。
// 超时/terminate 由宿主页面负责（浏览器 wasm 无法中断）。

import { encodeEvents } from "./chdl.js";

const MAX_GUEST_MEMORY = 64 * 1024 * 1024;

let exportsObj = null;
let memory = null;
let eventsPtr = 0;
let eventsCap = 4096;
let state = new Uint8Array(0);
let pointers = [];
let w = 0;
let h = 0;
let dpr = 1;
let nowMs = 0;
let scheduled = false;

self.onmessage = (e) => {
  try {
    const msg = e.data;
    switch (msg.type) {
      case "init":
        init(msg);
        break;
      case "state":
        state = new Uint8Array(msg.state || []);
        schedule();
        break;
      case "pointer":
        pointers.push(msg.pointer);
        if (pointers.length > 64) pointers.shift();
        schedule();
        break;
      case "tick":
        nowMs = msg.now_ms >>> 0;
        schedule();
        break;
      case "resize":
        w = msg.w;
        h = msg.h;
        dpr = msg.dpr;
        schedule();
        break;
      default:
        break;
    }
  } catch (err) {
    postError(err);
  }
};

async function init(msg) {
  if (exportsObj) throw new Error("worker 已初始化");
  const { instance } = await WebAssembly.instantiate(msg.wasm, {});
  exportsObj = instance.exports;
  memory = exportsObj.memory;
  if (!(memory instanceof WebAssembly.Memory)) {
    throw new Error("guest 必须导出 memory");
  }
  if (typeof exportsObj.alloc !== "function" || typeof exportsObj.render !== "function") {
    throw new Error("guest 必须导出 alloc/render");
  }
  if (memory.buffer.byteLength > MAX_GUEST_MEMORY) {
    throw new Error("guest 内存超过 64MiB 上限");
  }
  w = msg.w;
  h = msg.h;
  dpr = msg.dpr;
  ensureEvents(eventsCap);
  schedule();
}

function ensureEvents(n) {
  const need = Math.max(n, eventsCap);
  if (need <= eventsCap && eventsPtr) return;
  eventsCap = Math.max(need, 4096);
  eventsPtr = exportsObj.alloc(eventsCap);
  if (!eventsPtr) throw new Error("guest alloc 失败");
}

function schedule() {
  if (scheduled || !exportsObj) return;
  scheduled = true;
  setTimeout(() => {
    scheduled = false;
    try {
      renderFrame();
    } catch (err) {
      postError(err);
    }
  }, 0);
}

function renderFrame() {
  const ev = encodeEvents({
    now_ms: nowMs,
    w,
    h,
    dpr,
    state,
    pointer: pointers,
  });
  pointers = [];
  ensureEvents(ev.length);
  new Uint8Array(memory.buffer, eventsPtr, ev.length).set(ev);

  const ptr = exportsObj.render(eventsPtr, ev.length);
  const buf = memory.buffer;
  if (buf.byteLength > MAX_GUEST_MEMORY) {
    throw new Error("guest 内存在运行中超过 64MiB 上限");
  }
  const dv = new DataView(buf);
  const status = dv.getUint32(ptr, true);
  if (status !== 0) throw new Error("guest status " + status);
  const dlPtr = dv.getUint32(ptr + 4, true);
  const dlLen = dv.getUint32(ptr + 8, true);
  const actPtr = dv.getUint32(ptr + 12, true);
  const actLen = dv.getUint32(ptr + 16, true);
  if (dlPtr + dlLen > buf.byteLength || actPtr + actLen > buf.byteLength) {
    throw new Error("guest 输出越界");
  }
  const dl = new Uint8Array(buf, dlPtr, dlLen).slice();
  const actions = new Uint8Array(buf, actPtr, actLen).slice();
  self.postMessage({ type: "frame", dl: dl.buffer, actions: actions.buffer }, [
    dl.buffer,
    actions.buffer,
  ]);
}

function postError(err) {
  self.postMessage({ type: "error", message: String(err && err.message ? err.message : err) });
}
