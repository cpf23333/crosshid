//! CHDL v1 guest SDK.
//!
//! 设备包用这个 crate 生成 display list 与 events blob，宿主（overlay 页面）
//! 解析后绘制。wire format 以本文件的常量和测试为准（spec §4.2）。
//!
//! 不依赖 wasm-bindgen：guest 是纯 wasm（零 import），宿主把 events 写进
//! guest 内存后调用 `render`，再从 guest 内存读回输出。

/// 显示列表头 magic，小端 u32：`CHDL`。
pub const MAGIC: [u8; 4] = *b"CHDL";
/// 当前 wire format 版本。
pub const VERSION: u16 = 1;
/// 显示列表头长度：magic/version/flags/cmd_count/str_bytes/cmd_offset/str_offset。
pub const HEADER_LEN: usize = 24;
/// output header 长度：5 × u32。
pub const OUTPUT_HEADER_LEN: usize = 20;

pub const OP_RECT: u16 = 0x01;
pub const OP_CIRCLE: u16 = 0x02;
pub const OP_ARC: u16 = 0x03;
pub const OP_LINE: u16 = 0x04;
pub const OP_TEXT: u16 = 0x05;
pub const OP_CLIP_PUSH: u16 = 0x06;
pub const OP_CLIP_POP: u16 = 0x07;
/// v1.1 预留，v1 宿主不实现。
pub const OP_RAW: u16 = 0x08;

pub const FLAG_WRAP: u16 = 1 << 2;
pub const FLAG_BASELINE_MIDDLE: u16 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left = 0,
    Center = 1,
    Right = 2,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pointer {
    pub kind: u32,
    pub x: f32,
    pub y: f32,
    pub button: u32,
    pub wheel: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Events {
    pub now_ms: u32,
    pub w: f32,
    pub h: f32,
    pub dpr: f32,
    pub state: Vec<u8>,
    pub pointer: Vec<Pointer>,
}

/// 生成一帧的 display list 与 actions（两者分开交给 output header 指向）。
#[derive(Debug, Default)]
pub struct Builder {
    w: f32,
    h: f32,
    cmds: Vec<u8>,
    strings: Vec<u8>,
    actions: Vec<u8>,
    cmd_count: u32,
    /// TEXT 命令里 str_off 字段在 `cmds` 中的位置，以及字符串在字符串区里的相对 offset；
    /// finish 时统一回填成绝对 offset（字符串区跟在所有命令之后）。
    text_patches: Vec<(usize, usize)>,
}

impl Builder {
    pub fn new(w: f32, h: f32) -> Self {
        Self {
            w,
            h,
            ..Self::default()
        }
    }

    /// 画布尺寸（逻辑像素），供 guest 自适应；不写入 display list。
    pub fn size(&self) -> (f32, f32) {
        (self.w, self.h)
    }

    fn push(&mut self, op: u16, payload: &[u8]) {
        self.cmds.extend_from_slice(&op.to_le_bytes());
        self.cmds
            .extend_from_slice(&(payload.len() as u16).to_le_bytes());
        self.cmds.extend_from_slice(payload);
        self.cmd_count += 1;
    }

    pub fn rect(mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32) -> Self {
        let mut p = Vec::with_capacity(24);
        for v in [x, y, w, h, radius] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&color.to_le_bytes());
        self.push(OP_RECT, &p);
        self
    }

    pub fn circle(mut self, cx: f32, cy: f32, r: f32, color: u32) -> Self {
        let mut p = Vec::with_capacity(16);
        for v in [cx, cy, r] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&color.to_le_bytes());
        self.push(OP_CIRCLE, &p);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn arc(
        mut self,
        cx: f32,
        cy: f32,
        r: f32,
        start_deg: f32,
        sweep_deg: f32,
        width: f32,
        color: u32,
    ) -> Self {
        let mut p = Vec::with_capacity(28);
        for v in [cx, cy, r, start_deg, sweep_deg, width] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&color.to_le_bytes());
        self.push(OP_ARC, &p);
        self
    }

    pub fn line(mut self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, color: u32) -> Self {
        let mut p = Vec::with_capacity(24);
        for v in [x1, y1, x2, y2, width] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&color.to_le_bytes());
        self.push(OP_LINE, &p);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text(
        mut self,
        x: f32,
        y: f32,
        size: f32,
        color: u32,
        align: Align,
        wrap_w: f32,
        s: &str,
    ) -> Self {
        let rel = self.strings.len();
        let bytes = s.as_bytes();
        self.strings.extend_from_slice(bytes);

        let mut flags = align as u16;
        if wrap_w > 0.0 {
            flags |= FLAG_WRAP;
        }

        let mut p = Vec::with_capacity(30);
        for v in [x, y, size] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        p.extend_from_slice(&color.to_le_bytes());
        p.extend_from_slice(&flags.to_le_bytes());
        p.extend_from_slice(&0u32.to_le_bytes()); // finish 时回填绝对 offset
        p.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        p.extend_from_slice(&wrap_w.to_le_bytes());
        self.push(OP_TEXT, &p);
        // payload 起点 = cmds.len()-30；str_off 在 payload 偏移 18。
        let patch_pos = self.cmds.len() - 30 + 18;
        self.text_patches.push((patch_pos, rel));
        self
    }

    pub fn clip_push(mut self, x: f32, y: f32, w: f32, h: f32) -> Self {
        let mut p = Vec::with_capacity(16);
        for v in [x, y, w, h] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        self.push(OP_CLIP_PUSH, &p);
        self
    }

    pub fn clip_pop(mut self) -> Self {
        self.push(OP_CLIP_POP, &[]);
        self
    }

    pub fn action(mut self, id: u32, value: i64) -> Self {
        self.actions.extend_from_slice(&id.to_le_bytes());
        self.actions.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// 返回 `(display_list, actions)`；actions 是 `id: u32 + value: i64` 的数组。
    pub fn finish(self) -> (Vec<u8>, Vec<u8>) {
        let Builder {
            mut cmds,
            strings,
            actions,
            cmd_count,
            text_patches,
            ..
        } = self;
        let cmd_offset = HEADER_LEN;
        let str_offset = HEADER_LEN + cmds.len();
        for (pos, rel) in text_patches {
            let abs = (str_offset + rel) as u32;
            cmds[pos..pos + 4].copy_from_slice(&abs.to_le_bytes());
        }

        let mut dl = Vec::with_capacity(str_offset + strings.len());
        dl.extend_from_slice(&MAGIC);
        dl.extend_from_slice(&VERSION.to_le_bytes());
        dl.extend_from_slice(&0u16.to_le_bytes());
        dl.extend_from_slice(&cmd_count.to_le_bytes());
        dl.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        dl.extend_from_slice(&(cmd_offset as u32).to_le_bytes());
        dl.extend_from_slice(&(str_offset as u32).to_le_bytes());
        dl.extend_from_slice(&cmds);
        dl.extend_from_slice(&strings);
        (dl, actions)
    }
}

/// events blob：version u8 + now_ms u32 + w/h/dpr f32 + state + pointer。
pub fn encode_events(ev: &Events) -> Vec<u8> {
    let mut out = Vec::with_capacity(21 + ev.state.len() + 4 + ev.pointer.len() * 20);
    out.push(1u8);
    out.extend_from_slice(&ev.now_ms.to_le_bytes());
    for v in [ev.w, ev.h, ev.dpr] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(ev.state.len() as u32).to_le_bytes());
    out.extend_from_slice(&ev.state);
    out.extend_from_slice(&(ev.pointer.len() as u32).to_le_bytes());
    for p in &ev.pointer {
        out.extend_from_slice(&p.kind.to_le_bytes());
        out.extend_from_slice(&p.x.to_le_bytes());
        out.extend_from_slice(&p.y.to_le_bytes());
        out.extend_from_slice(&p.button.to_le_bytes());
        out.extend_from_slice(&p.wheel.to_le_bytes());
    }
    out
}

/// 写 guest 内存里的 output header（5 × u32，小端）。
pub fn write_header(
    mem: &mut [u8],
    status: u32,
    dl_ptr: u32,
    dl_len: u32,
    actions_ptr: u32,
    actions_len: u32,
) {
    assert!(mem.len() >= OUTPUT_HEADER_LEN, "output header 需要 20 字节");
    for (i, v) in [status, dl_ptr, dl_len, actions_ptr, actions_len]
        .into_iter()
        .enumerate()
    {
        mem[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
}
