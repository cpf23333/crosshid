// CHDL v1：display list 解析 + Canvas2D 渲染 + events 编码。
//
// 纯 ES module，无第三方依赖；Node 测试见 chdl.test.mjs。
// wire format 与 crates/chdl（Rust guest SDK）保持一致。

export class ChdlError extends Error {}

export const LIMITS = Object.freeze({
  dlBytes: 256 * 1024,
  commands: 4096,
  textChars: 512,
  actions: 32,
});

const OP = {
  RECT: 0x01,
  CIRCLE: 0x02,
  ARC: 0x03,
  LINE: 0x04,
  TEXT: 0x05,
  CLIP_PUSH: 0x06,
  CLIP_POP: 0x07,
  RAW: 0x08,
};

const MAGIC = [0x43, 0x48, 0x44, 0x4c]; // "CHDL"

function dvOf(buf) {
  return new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
}

function textOf(buf, off, len) {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(buf.subarray(off, off + len));
  } catch {
    throw new ChdlError("text 不是合法 UTF-8");
  }
}

/**
 * 解析 guest 返回的 display list。
 * @param {Uint8Array} buf
 * @param {{dlBytes:number,commands:number,textChars:number,actions:number}} [limits]
 */
export function parse(buf, limits = LIMITS) {
  if (!(buf instanceof Uint8Array)) {
    throw new ChdlError("display list 必须是 Uint8Array");
  }
  if (buf.length < 24) throw new ChdlError("display list 过短");
  if (buf.length > limits.dlBytes) throw new ChdlError("display list 超过大小上限");
  for (let i = 0; i < 4; i++) {
    if (buf[i] !== MAGIC[i]) throw new ChdlError("bad magic（不是 CHDL）");
  }

  const dv = dvOf(buf);
  const version = dv.getUint16(4, true);
  if (version !== 1) throw new ChdlError(`unsupported CHDL version ${version}`);

  const cmdCount = dv.getUint32(8, true);
  const strBytes = dv.getUint32(12, true);
  const cmdOff = dv.getUint32(16, true);
  const strOff = dv.getUint32(20, true);

  if (cmdCount > limits.commands) throw new ChdlError("命令数超过上限");
  if (cmdOff < 24 || cmdOff > buf.length) throw new ChdlError("cmd_offset 越界");
  if (strOff < cmdOff || strOff + strBytes > buf.length) {
    throw new ChdlError("string 区域越界");
  }

  const commands = [];
  let p = cmdOff;
  for (let i = 0; i < cmdCount; i++) {
    if (p + 4 > buf.length) throw new ChdlError("命令头越界");
    const op = dv.getUint16(p, true);
    const len = dv.getUint16(p + 2, true);
    if (p + 4 + len > buf.length) throw new ChdlError("命令体越界");
    const q = p + 4;

    switch (op) {
      case OP.RECT: {
        expectLen(len, 24, "RECT");
        commands.push({
          op: "rect",
          x: dv.getFloat32(q, true),
          y: dv.getFloat32(q + 4, true),
          w: dv.getFloat32(q + 8, true),
          h: dv.getFloat32(q + 12, true),
          radius: dv.getFloat32(q + 16, true),
          color: dv.getUint32(q + 20, true),
        });
        break;
      }
      case OP.CIRCLE: {
        expectLen(len, 16, "CIRCLE");
        commands.push({
          op: "circle",
          cx: dv.getFloat32(q, true),
          cy: dv.getFloat32(q + 4, true),
          r: dv.getFloat32(q + 8, true),
          color: dv.getUint32(q + 12, true),
        });
        break;
      }
      case OP.ARC: {
        expectLen(len, 28, "ARC");
        commands.push({
          op: "arc",
          cx: dv.getFloat32(q, true),
          cy: dv.getFloat32(q + 4, true),
          r: dv.getFloat32(q + 8, true),
          start: dv.getFloat32(q + 12, true),
          sweep: dv.getFloat32(q + 16, true),
          width: dv.getFloat32(q + 20, true),
          color: dv.getUint32(q + 24, true),
        });
        break;
      }
      case OP.LINE: {
        expectLen(len, 24, "LINE");
        commands.push({
          op: "line",
          x1: dv.getFloat32(q, true),
          y1: dv.getFloat32(q + 4, true),
          x2: dv.getFloat32(q + 8, true),
          y2: dv.getFloat32(q + 12, true),
          width: dv.getFloat32(q + 16, true),
          color: dv.getUint32(q + 20, true),
        });
        break;
      }
      case OP.TEXT: {
        expectLen(len, 30, "TEXT");
        const off = dv.getUint32(q + 18, true);
        const n = dv.getUint32(q + 22, true);
        if (off < strOff || off + n > strOff + strBytes) {
          throw new ChdlError("TEXT string offset 越界");
        }
        const text = textOf(buf, off, n);
        if ([...text].length > limits.textChars) {
          throw new ChdlError("TEXT 超过字符数上限");
        }
        const flags = dv.getUint16(q + 16, true);
        commands.push({
          op: "text",
          x: dv.getFloat32(q, true),
          y: dv.getFloat32(q + 4, true),
          size: dv.getFloat32(q + 8, true),
          color: dv.getUint32(q + 12, true),
          align: flags & 0x03,
          wrap: (flags & 0x04) !== 0,
          wrapW: dv.getFloat32(q + 26, true),
          text,
        });
        break;
      }
      case OP.CLIP_PUSH: {
        expectLen(len, 16, "CLIP_PUSH");
        commands.push({
          op: "clip_push",
          x: dv.getFloat32(q, true),
          y: dv.getFloat32(q + 4, true),
          w: dv.getFloat32(q + 8, true),
          h: dv.getFloat32(q + 12, true),
        });
        break;
      }
      case OP.CLIP_POP: {
        expectLen(len, 0, "CLIP_POP");
        commands.push({ op: "clip_pop" });
        break;
      }
      case OP.RAW: {
        // v1 不实现，但保留解析形状供 v1.1。
        commands.push({ op: "raw", skipped: true });
        break;
      }
      default:
        throw new ChdlError(`未知 op 0x${op.toString(16)}`);
    }
    p += 4 + len;
  }

  return { commands };
}

function expectLen(actual, expected, name) {
  if (actual !== expected) {
    throw new ChdlError(`${name} 载荷长度错误: ${actual}（期望 ${expected}）`);
  }
}

/**
 * 解析 guest 返回的 actions 缓冲：id u32 + value i64（小端）。
 * @param {Uint8Array} buf
 */
export function parseActions(buf, limits = LIMITS) {
  if (!(buf instanceof Uint8Array)) throw new ChdlError("actions 必须是 Uint8Array");
  if (buf.length % 12 !== 0) throw new ChdlError("actions 长度不是 12 的倍数");
  const count = buf.length / 12;
  if (count > limits.actions) throw new ChdlError("actions 数量超过上限");
  const dv = dvOf(buf);
  const out = [];
  for (let i = 0; i < count; i++) {
    const id = dv.getUint32(i * 12, true);
    const value = Number(dv.getBigInt64(i * 12 + 4, true));
    out.push({ id, value });
  }
  return out;
}

/**
 * 编码 events blob（与 Rust SDK 的 encode_events 一致）。
 * @param {{now_ms:number,w:number,h:number,dpr:number,state?:Uint8Array,pointer?:Array}} ev
 */
export function encodeEvents(ev) {
  const state = ev.state || new Uint8Array(0);
  const pointers = ev.pointer || [];
  const buf = new Uint8Array(21 + state.length + 4 + pointers.length * 20);
  const dv = new DataView(buf.buffer);
  buf[0] = 1;
  dv.setUint32(1, ev.now_ms >>> 0, true);
  dv.setFloat32(5, ev.w, true);
  dv.setFloat32(9, ev.h, true);
  dv.setFloat32(13, ev.dpr, true);
  dv.setUint32(17, state.length, true);
  buf.set(state, 21);
  let p = 21 + state.length;
  dv.setUint32(p, pointers.length, true);
  p += 4;
  for (const pt of pointers) {
    dv.setUint32(p, pt.kind, true);
    dv.setFloat32(p + 4, pt.x, true);
    dv.setFloat32(p + 8, pt.y, true);
    dv.setUint32(p + 12, pt.button, true);
    dv.setFloat32(p + 16, pt.wheel, true);
    p += 20;
  }
  return buf;
}

function cssColor(c) {
  const r = (c >>> 24) & 0xff;
  const g = (c >>> 16) & 0xff;
  const b = (c >>> 8) & 0xff;
  const a = c & 0xff;
  return `rgba(${r},${g},${b},${a / 255})`;
}

/**
 * 把 parse() 的命令画到 Canvas2D 上；调用方负责 clear/尺寸/DPR。
 * @param {CanvasRenderingContext2D} ctx
 * @param {Array} commands
 * @param {{font?:string}} [opts]
 */
export function draw(ctx, commands, opts = {}) {
  const font = opts.font || '"Microsoft YaHei UI", "Segoe UI", sans-serif';
  for (const c of commands) {
    switch (c.op) {
      case "rect":
        ctx.fillStyle = cssColor(c.color);
        ctx.beginPath();
        if (c.radius > 0) {
          ctx.roundRect(c.x, c.y, c.w, c.h, c.radius);
        } else {
          ctx.rect(c.x, c.y, c.w, c.h);
        }
        ctx.fill();
        break;
      case "circle":
        ctx.fillStyle = cssColor(c.color);
        ctx.beginPath();
        ctx.arc(c.cx, c.cy, c.r, 0, Math.PI * 2);
        ctx.fill();
        break;
      case "arc":
        ctx.strokeStyle = cssColor(c.color);
        ctx.lineWidth = c.width;
        ctx.beginPath();
        ctx.arc(
          c.cx,
          c.cy,
          c.r,
          (c.start * Math.PI) / 180,
          ((c.start + c.sweep) * Math.PI) / 180
        );
        ctx.stroke();
        break;
      case "line":
        ctx.strokeStyle = cssColor(c.color);
        ctx.lineWidth = c.width;
        ctx.beginPath();
        ctx.moveTo(c.x1, c.y1);
        ctx.lineTo(c.x2, c.y2);
        ctx.stroke();
        break;
      case "text": {
        ctx.fillStyle = cssColor(c.color);
        ctx.font = `${c.size}px ${font}`;
        ctx.textAlign = c.align === 1 ? "center" : c.align === 2 ? "right" : "left";
        ctx.textBaseline = "alphabetic";
        if (c.wrap && c.wrapW > 0) {
          const lines = wrap(ctx, c.text, c.wrapW);
          const lineH = c.size * 1.25;
          lines.forEach((line, i) => ctx.fillText(line, c.x, c.y + i * lineH));
        } else {
          ctx.fillText(c.text, c.x, c.y);
        }
        break;
      }
      case "clip_push":
        ctx.save();
        ctx.beginPath();
        ctx.rect(c.x, c.y, c.w, c.h);
        ctx.clip();
        break;
      case "clip_pop":
        ctx.restore();
        break;
      default:
        break;
    }
  }
}

function wrap(ctx, text, width) {
  const lines = [];
  let line = "";
  for (const ch of [...text]) {
    const next = line + ch;
    if (line && ctx.measureText(next).width > width) {
      lines.push(line);
      line = ch;
    } else {
      line = next;
    }
  }
  if (line) lines.push(line);
  return lines;
}
