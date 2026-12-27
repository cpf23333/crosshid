import { Text, View, host, mount, signal } from "nsh";

function Overlay() {
  const info = signal<any>(null);
  const caps = signal<any[]>([]);
  const listenVals = signal<Record<string, number>>({});
  const status = signal("");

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

  async function reload() {
    try {
      const list: any = await host.call("ov.caps");
      caps.set(list);
    } catch (e: any) {
      status.set("读取失败: " + (e.message || e));
    }
  }

  async function init() {
    try {
      info.set(await host.call("ov.info"));
      await reload();
    } catch (e: any) {
      status.set("初始化失败: " + (e.message || e));
    }
  }

  async function poll() {
    try {
      listenVals.set(await host.call("ov.listen"));
    } catch (_) {
      // 轮询失败不打断界面
    }
  }

  async function applyChoice(cap: any, value: number) {
    try {
      if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame) {
        const vars: any = {};
        vars[cap.param || "value"] = value;
        await host.call("ov.action", { cap: cap.key, vars: vars });
      } else {
        await host.call("ov.set", { cap: cap.key, value: value });
      }
      await reload();
      status.set(cap.name + " 已更新");
    } catch (e: any) {
      status.set(cap.name + " 失败: " + (e.message || e));
    }
  }

  async function applyNumber(cap: any, value: number) {
    if (cap.min !== null && value < cap.min) value = cap.min;
    if (cap.max !== null && value > cap.max) value = cap.max;
    try {
      if ((cap.kind === "write" || cap.kind === "read_write") && cap.frame && cap.param) {
        const vars: any = {};
        vars[cap.param] = value;
        await host.call("ov.action", { cap: cap.key, vars: vars });
      } else {
        await host.call("ov.set", { cap: cap.key, value: value });
      }
      await reload();
      status.set(cap.name + " → " + value);
    } catch (e: any) {
      status.set(cap.name + " 失败: " + (e.message || e));
    }
  }

  init();
  setInterval(poll, 2000);

  const listenCap = () => caps().filter((c: any) => c.kind === "listen")[0];
  const rangeCap = () =>
    caps().filter(
      (c: any) => c.kind !== "listen" && c.choices.length === 0 && c.min !== null && c.max !== null,
    )[0];
  const choiceCap = () => caps().filter((c: any) => c.choices.length > 0)[0];

  return (
    <View class="flex-1 rounded-2xl bg-neutral-900 p-4 gap-2 border border-white/10">
      <View class="flex-row items-center justify-between" desktop={{ windowDrag: true }}>
        <Text class="text-white/70 text-xs">{info() ? info().name : "CrossHid"} · 每包 AppView</Text>
        <Text class="text-emerald-400 text-xs">{info() ? info().id : ""}</Text>
      </View>

      {listenCap() ? (
        <View class="flex-row items-end gap-2">
          <Text class="text-white text-2xl font-semibold">
            {capValue(listenCap()) === null || capValue(listenCap()) === undefined
              ? "—"
              : `${capValue(listenCap())}${listenCap().unit || ""}`}
          </Text>
          <Text class="text-white/50 text-xs mb-1">{listenCap().name}</Text>
        </View>
      ) : null}

      {rangeCap() ? (
        <View class="flex-row items-center gap-2">
          <Text class="text-white/60 text-xs">{rangeCap().name}</Text>
          <View
            class="rounded-md bg-white/10 px-3 py-1 active:bg-white/20"
            onPress={() => applyNumber(rangeCap(), (capValue(rangeCap()) ?? rangeCap().min) - stepOf(rangeCap()))}
          >
            <Text class="text-white text-sm">−</Text>
          </View>
          <Text class="text-white text-base font-semibold">
            {capValue(rangeCap()) === null ? "—" : capValue(rangeCap())}
          </Text>
          <View
            class="rounded-md bg-white/10 px-3 py-1 active:bg-white/20"
            onPress={() => applyNumber(rangeCap(), (capValue(rangeCap()) ?? rangeCap().min) + stepOf(rangeCap()))}
          >
            <Text class="text-white text-sm">+</Text>
          </View>
        </View>
      ) : null}

      {choiceCap() ? (
        <View class="gap-1">
          <Text class="text-white/60 text-xs">{choiceCap().name}</Text>
          <View class="flex-row flex-wrap gap-1">
            {choiceCap().choices.slice(0, 6).map((ch: any) => (
              <View
                class="rounded-md px-2 py-1"
                style={{
                  backgroundColor: capValue(choiceCap()) === ch.value ? "#0284c7" : "rgba(255,255,255,0.08)",
                }}
                onPress={() => applyChoice(choiceCap(), ch.value)}
              >
                <Text class="text-white text-xs">{ch.label}</Text>
              </View>
            ))}
          </View>
        </View>
      ) : null}

      <Text class="text-amber-400 text-xs">{status()}</Text>
    </View>
  );
}

mount(Overlay);
