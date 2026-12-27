import { Text, View, mount } from "nsh";

// 设备包通过 `ui/overlay.js` 提供的自定义 TSX overlay 示例。
function Overlay() {
  return (
    <View class="flex-1 rounded-2xl bg-neutral-900 p-4 gap-2 border border-sky-400">
      <View class="flex-row items-center justify-between" desktop={{ windowDrag: true }}>
        <Text class="text-sky-400 text-sm">自定义 TSX overlay · CUSTOM OK</Text>
        <Text class="text-white/60 text-xs">设备包提供</Text>
      </View>
      <Text class="text-white text-xs">这个窗口来自设备包的 ui/overlay.js，不是通用 overlay bundle。</Text>
    </View>
  );
}

mount(Overlay);
