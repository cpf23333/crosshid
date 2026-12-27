import { View, WebView, host, mount, signal } from "nsh";

// The CHDL runtime page still calls the Tauri command names. Map its generic
// `window.__TAURI__.core.invoke(cmd, args)` calls to this AppView's NSH host channel.
const SHIM = `(function () {
  var pending = new Map();
  var seq = 0;
  window.__TAURI__ = { core: { invoke: function (cmd, args) {
    return new Promise(function (resolve, reject) {
      var id = ++seq;
      pending.set(id, { resolve: resolve, reject: reject });
      window.nsh.postMessage(JSON.stringify({ id: id, cmd: cmd, args: args || {} }));
    });
  } } };
  window.addEventListener("message", function (ev) {
    var msg;
    try { msg = JSON.parse(ev.data); } catch (e) { return; }
    if (!msg || msg.id === undefined || !pending.has(msg.id)) return;
    var p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.ok) p.resolve(msg.value); else p.reject(new Error(msg.error || "host error"));
  });
})();`;

function Root() {
  const html = signal("");
  let webRef: any = null;

  async function onWebMessage(raw: any) {
    let req: any;
    try {
      req = JSON.parse(raw);
    } catch (_) {
      return;
    }
    if (!req || req.id === undefined) return;
    let ok = true;
    let value: any = null;
    let error: any = "";
    try {
      // The CHDL runtime is written against the Tauri command names. Accept both
      // those and our NSH dot names on this trusted, host-only channel.
      const map: Record<string, string> = {
        overlay_get: "overlay.get",
        overlay_catalog: "overlay.catalog",
        overlay_state: "overlay.state",
        overlay_action: "overlay.action",
        overlay_html: "overlay.html",
        overlay_asset: "asset.read",
      };
      const cmd = map[req.cmd] || req.cmd;
      value = await host.call(cmd, req.args || {});
    } catch (e: any) {
      ok = false;
      error = e && e.message ? e.message : String(e);
    }
    if (webRef) webRef.postMessage(JSON.stringify({ id: req.id, ok: ok, value: value, error: error }));
  }

  async function init() {
    try {
      const r: any = await host.call("overlay.html");
      html.set(r.html || "");
    } catch (e: any) {
      html.set("<html><body style='background:transparent;color:#f88'>overlay.html error</body></html>");
    }
  }
  init();

  return (
    <View class="flex-1" style={{ backgroundColor: "transparent" }}>
      <WebView
        ref={(r: any) => {
          webRef = r;
        }}
        class="flex-1"
        html={html()}
        injectedJavaScriptBeforeContentLoaded={SHIM}
        onMessage={(e: any) => onWebMessage(e.data)}
      />
      <View
        style={{ position: "absolute", left: 0, right: 0, top: 0, height: 18 }}
        desktop={{ windowDrag: true }}
      />
    </View>
  );
}

mount(Root);
