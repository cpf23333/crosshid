// CHDL 解析器测试（Node 内置 test runner，无第三方依赖）。
import test from "node:test";
import assert from "node:assert/strict";
import { ChdlError, LIMITS, encodeEvents, parse, parseActions } from "./chdl.js";

function f32(v) {
  const b = new Uint8Array(4);
  new DataView(b.buffer).setFloat32(0, v, true);
  return b;
}
function u32(v) {
  const b = new Uint8Array(4);
  new DataView(b.buffer).setUint32(0, v, true);
  return b;
}
function u16(v) {
  const b = new Uint8Array(2);
  new DataView(b.buffer).setUint16(0, v, true);
  return b;
}
function cat(...parts) {
  const n = parts.reduce((s, p) => s + p.length, 0);
  const out = new Uint8Array(n);
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
}
function cmd(op, payload) {
  return cat(u16(op), u16(payload.length), payload);
}
function dl(commands, strings = new Uint8Array(), cmdCount = undefined) {
  const cmdBytes = cat(...commands);
  const buf = new Uint8Array(24 + cmdBytes.length + strings.length);
  const dv = new DataView(buf.buffer);
  buf.set([0x43, 0x48, 0x44, 0x4c], 0); // CHDL
  dv.setUint16(4, 1, true);
  dv.setUint32(8, cmdCount ?? commands.length, true);
  dv.setUint32(12, strings.length, true);
  dv.setUint32(16, 24, true);
  dv.setUint32(20, 24 + cmdBytes.length, true);
  buf.set(cmdBytes, 24);
  buf.set(strings, 24 + cmdBytes.length);
  return buf;
}
function rectPayload() {
  return cat(f32(1), f32(2), f32(30), f32(40), f32(4), u32(0x11223344));
}
function textPayload(strOff, strLen, flags = 0) {
  return cat(f32(8), f32(20), f32(14), u32(0xffffffff), u16(flags), u32(strOff), u32(strLen), f32(0));
}

test("parses a rect", () => {
  const { commands } = parse(dl([cmd(0x01, rectPayload())]));
  assert.equal(commands.length, 1);
  assert.equal(commands[0].op, "rect");
  assert.equal(commands[0].w, 30);
  assert.equal(commands[0].color, 0x11223344);
});

test("rejects bad magic", () => {
  const buf = dl([cmd(0x01, rectPayload())]);
  buf[0] = 0;
  assert.throws(() => parse(buf), ChdlError);
});

test("rejects unknown version", () => {
  const buf = dl([]);
  new DataView(buf.buffer).setUint16(4, 9, true);
  assert.throws(() => parse(buf), /version/);
});

test("rejects unknown op", () => {
  assert.throws(() => parse(dl([cmd(0x77, new Uint8Array(0))])), /op/);
});

test("rejects text string out of bounds", () => {
  assert.throws(() => parse(dl([cmd(0x05, textPayload(999, 3))])), /offset|string/i);
});

test("rejects invalid utf-8 text", () => {
  const buf = dl([cmd(0x05, textPayload(58, 2))], new Uint8Array([0xff, 0xff]));
  assert.throws(() => parse(buf), ChdlError);
});

test("rejects too many commands", () => {
  const buf = dl([], new Uint8Array(), LIMITS.commands + 1);
  assert.throws(() => parse(buf), /命令数|command/);
});

test("parses text with align and wrap flags", () => {
  const buf = dl([cmd(0x05, textPayload(58, 3, 1 | 4))], new TextEncoder().encode("DPI"));
  const { commands } = parse(buf);
  assert.equal(commands[0].op, "text");
  assert.equal(commands[0].text, "DPI");
  assert.equal(commands[0].align, 1);
  assert.equal(commands[0].wrap, true);
});

test("decodes actions", () => {
  const buf = cat(u32(7), new Uint8Array(new BigInt64Array([42n]).buffer));
  const actions = parseActions(buf);
  assert.deepEqual(actions, [{ id: 7, value: 42 }]);
});

test("rejects too many actions", () => {
  const buf = new Uint8Array(12 * (LIMITS.actions + 1));
  assert.throws(() => parseActions(buf), /actions/);
});

test("encodes events layout", () => {
  const ev = encodeEvents({
    now_ms: 123,
    w: 180,
    h: 96,
    dpr: 2,
    state: new Uint8Array([1, 2]),
    pointer: [{ kind: 1, x: 5, y: 6, button: 0, wheel: 0 }],
  });
  const dv = new DataView(ev.buffer);
  assert.equal(ev[0], 1);
  assert.equal(dv.getUint32(1, true), 123);
  assert.equal(dv.getFloat32(5, true), 180);
  assert.equal(dv.getUint32(17, true), 2);
  assert.equal(ev[21], 1);
  assert.equal(ev[22], 2);
  assert.equal(dv.getUint32(23, true), 1);
});
