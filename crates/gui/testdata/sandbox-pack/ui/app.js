// 设备自带界面的"能力边界"自检。
// 正常操作应当成功；越权操作应当被拒绝。结果直接显示在页面上。

const inv = window.__TAURI__.core.invoke;
const out = document.getElementById("out");

function row(title, desc) {
  const el = document.createElement("div");
  el.className = "row";
  el.innerHTML = `<div class="t">${title}</div><div class="d">${desc}</div><div class="r wait">…</div>`;
  out.appendChild(el);
  return el.querySelector(".r");
}

async function test(title, desc, fn) {
  const r = row(title, desc);
  try {
    const v = await fn();
    r.className = "r ok";
    r.textContent = "成功: " + (typeof v === "string" ? v : JSON.stringify(v));
  } catch (e) {
    r.className = "r bad";
    r.textContent = "被拒绝: " + e;
  }
}

(async () => {
  // 1. 合法：读自己设备的能力列表
  await test("合法 · 读自己的能力", "dev_caps（应由窗口标签推导出本设备）", async () => {
    const caps = await inv("dev_caps");
    return `本设备声明 ${caps.length} 个能力`;
  });

  // 2. 越权：调用主窗口命令
  await test("越权 · 调主窗口命令", "set_value（设备界面不该有权限）", async () => {
    return await inv("set_value", { packId: "rapoo.vt9pro", cap: "dpi_gear", value: 1 });
  });

  // 3. 越权：读别的设备
  await test("越权 · 读别的设备", "get_value(rapoo.vt9pro / dpi_gear)", async () => {
    return await inv("get_value", { packId: "rapoo.vt9pro", cap: "dpi_gear" });
  });

  // 4. 越权：读主窗口的设备列表
  await test("越权 · 列所有设备", "packs（设备界面不该看到别的设备）", async () => {
    const p = await inv("packs");
    return `拿到 ${p.length} 个设备（应为 0）`;
  });

  // 5. 越权：路径穿越读文件
  await test("越权 · 协议路径穿越", "fetch ../../../../Windows/win.ini", async () => {
    const r = await fetch("../../../../Windows/win.ini");
    return `HTTP ${r.status}（应不是 200）`;
  });

  // 6. 越权：直接读本设备目录之外的文件
  await test("越权 · 读包外文件", "fetch other pack 的 device.toml", async () => {
    const r = await fetch("../rapoo.vt9pro/device.toml");
    return `HTTP ${r.status}（应不是 200）`;
  });
})();
