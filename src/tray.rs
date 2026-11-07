//! 托盘 UI（跨平台：`tray-icon` + `winit`）。
//!
//! **容器里没有任何设备名。** 菜单完全由设备包生成：
//!
//! * 能力带 `labels` → 值列表子菜单（如鼠标 DPI 档位）
//! * 能力带 `frame` + `param` → 该参数的取值子菜单（如灯效、亮度）
//! * 能力带 `frame` 无参数 → 单个菜单项（如关灯）
//! * 能力声明 `group` → 与同组能力合并到一个子菜单
//!   （例：静态恒亮 + 动态灯效 → 同一个「灯效」菜单，顺序同官方软件）
//!
//! 菜单生成被抽成**纯数据**函数 [`plan_pack`]，所以可以用
//! `crosshid menu` 在没有图形环境的情况下验证层级是否正确。

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::StartCause;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};

use crate::device;
use crate::listener;
use crate::pack::{self, DevicePack};

pub struct TrayOptions {
    pub pack_dirs: Vec<String>,
}

// ---------------------------------------------------------------- 菜单计划（纯数据）

#[derive(Clone)]
pub enum Action {
    /// 通过写闸门设置某个能力（可回读设备，走 run_set）
    Set {
        pack: usize,
        cap: String,
        value: i64,
    },
    /// 发送固定帧动作（不可回读设备，走 run_action）
    Frame {
        pack: usize,
        cap: String,
        vars: BTreeMap<String, u8>,
    },
    /// 把托盘图标固定到任务栏
    PromoteIcon,
    Quit,
}

pub enum MenuNode {
    Item {
        label: String,
        action: Action,
    },
    Sub {
        title: String,
        items: Vec<(String, Action)>,
    },
}

/// 把一个设备包编译成菜单计划（纯数据，不碰 UI）。
pub fn plan_pack(pi: usize, p: &DevicePack) -> Vec<MenuNode> {
    // 当前 OS 不支持的包不进托盘菜单（与设备列表一致）。
    if !crate::platform::supported_here(p) {
        return Vec::new();
    }
    struct Entry {
        title: String,
        order: i64,
        items: Vec<(String, Action)>,
        group: Option<String>,
        inline: bool,
    }
    let mut entries: Vec<Entry> = Vec::new();

    for (cname, cap) in &p.capabilities {
        let title = cap.name.clone().unwrap_or_else(|| cname.clone());
        let order = cap.order.unwrap_or(50);

        // 当前状态（设备只写时来自状态槽记忆），用来在菜单里打 ✓
        let slot = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .and_then(|f| f.memorize.clone())
            .or_else(|| cap.restore.clone());
        let (memo_frame, memo_vars, memo_off) = match &slot {
            Some(s) => {
                let off = crate::device::remembered_off(&p.pack.id, s);
                match crate::device::remembered_state(&p.pack.id, s) {
                    Some((fr, vars)) => (Some(fr), vars, off),
                    None => (None, BTreeMap::new(), off),
                }
            }
            None => (None, BTreeMap::new(), false),
        };
        let frame_is_off = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .map(|f| f.off)
            .unwrap_or(false);
        let cap_selected = if frame_is_off {
            memo_off
        } else if cap.restore.is_some() {
            !memo_off && !memo_vars.is_empty()
        } else {
            match (&cap.frame, &memo_frame) {
                (Some(f), Some(m)) => f == m,
                _ => false,
            }
        };
        let marked_title = if cap_selected {
            format!("✓ {title}")
        } else {
            title.clone()
        };

        // (a) 带 labels 的能力（鼠标 DPI 档位）
        if !cap.labels.is_empty() {
            let mut sorted: Vec<(&String, &String)> = cap.labels.iter().collect();
            sorted.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
            let items = sorted
                .into_iter()
                .map(|(key, label)| {
                    (
                        label.clone(),
                        Action::Set {
                            pack: pi,
                            cap: cname.clone(),
                            value: key.parse().unwrap_or(0),
                        },
                    )
                })
                .collect();
            entries.push(Entry {
                title,
                order,
                items,
                group: cap.group.clone(),
                inline: false,
            });
            continue;
        }

        // (b0) restore 能力（开灯）：没有帧，直接调 run_action 恢复上次灯光状态
        let Some(frame_name) = cap.frame.clone() else {
            if cap.restore.is_some() {
                entries.push(Entry {
                    title: marked_title.clone(),
                    order,
                    items: vec![(
                        marked_title.clone(),
                        Action::Frame {
                            pack: pi,
                            cap: cname.clone(),
                            vars: BTreeMap::new(),
                        },
                    )],
                    group: cap.group.clone(),
                    inline: true,
                });
            }
            continue;
        };
        let Some(fr) = p.frames.get(&frame_name) else {
            continue;
        };

        // (b) 带 param 的能力 → 该参数取值列表
        if let Some(param) = cap.param.clone() {
            let Some(spec) = fr.params.get(&param) else {
                continue;
            };

            // 这里曾经有一道"没选过灯效就不给亮度入口"的拦截，防止第一次点亮度
            // 顺手把灯效改成 range 下限。现在引擎按状态槽记忆处理：槽为空时
            // 用 fallback_frame（不需要猜的参数形状），不会再污染灯效，故去掉。

            let values: Vec<(String, i64)> = if spec.labels.is_empty() {
                match &spec.range {
                    Some(r) => (r.min..=r.max).map(|v| (format!("{v}"), v)).collect(),
                    None => Vec::new(),
                }
            } else {
                let mut v: Vec<(String, i64)> = spec
                    .labels
                    .iter()
                    .map(|(k, name)| (name.clone(), k.parse().unwrap_or(0)))
                    .collect();
                v.sort_by_key(|(_, id)| *id);
                v
            };
            // 当前值：状态槽记忆优先，其次参数级记忆
            let current = memo_vars
                .get(&param)
                .map(|v| *v as i64)
                .or_else(|| crate::state::peek(&format!("{}:{}", p.pack.id, param)));
            let items = values
                .into_iter()
                .map(|(label, value)| {
                    let mut vars = BTreeMap::new();
                    vars.insert(param.clone(), value as u8);
                    // 当前项打 ✓（状态槽记忆或参数级记忆）
                    let label = if Some(value) == current {
                        format!("✓ {label}")
                    } else {
                        label
                    };
                    (
                        label,
                        Action::Frame {
                            pack: pi,
                            cap: cname.clone(),
                            vars,
                        },
                    )
                })
                .collect();
            entries.push(Entry {
                title,
                order,
                items,
                group: cap.group.clone(),
                inline: false,
            });
            continue;
        }

        // (c) 无参数固定帧
        let action = Action::Frame {
            pack: pi,
            cap: cname.clone(),
            vars: BTreeMap::new(),
        };
        entries.push(Entry {
            title: marked_title.clone(),
            order,
            items: vec![(marked_title, action)],
            group: cap.group.clone(),
            inline: true,
        });
    }

    // 合并同 group；其余按 order 排列
    let mut groups: BTreeMap<String, Vec<(i64, String, Action)>> = BTreeMap::new();
    let mut plain: Vec<Entry> = Vec::new();
    for e in entries {
        match e.group.clone() {
            Some(g) => {
                let slot = groups.entry(g).or_default();
                for (label, action) in e.items {
                    slot.push((e.order, label, action));
                }
            }
            None => plain.push(e),
        }
    }

    let mut nodes: Vec<MenuNode> = Vec::new();
    let mut group_names: Vec<String> = groups.keys().cloned().collect();
    group_names.sort();
    for gname in group_names {
        let mut items = groups.remove(&gname).unwrap_or_default();
        items.sort_by_key(|(o, _, _)| *o);
        nodes.push(MenuNode::Sub {
            title: gname,
            items: items.into_iter().map(|(_, l, a)| (l, a)).collect(),
        });
    }

    plain.sort_by_key(|e| e.order);
    for e in plain {
        if e.inline {
            if let Some((label, action)) = e.items.into_iter().next() {
                nodes.push(MenuNode::Item { label, action });
            }
        } else {
            nodes.push(MenuNode::Sub {
                title: e.title,
                items: e.items,
            });
        }
    }
    nodes
}

/// 无头验证：把菜单计划打印成文本（`crosshid menu`）。
pub fn dump_menu(pack_dirs: &[String]) -> Result<String, String> {
    let mut out = String::new();
    if pack_dirs.is_empty() {
        let dir = crate::settings::devices_dir();
        return Ok(format!(
            "没有找到设备包。设备包目录: {}\n（把设备包放进去，或用 `crosshid settings --data-dir <路径>` 改数据目录）\n",
            dir.display()
        ));
    }
    for dir in pack_dirs {
        let path = format!("{}/device.toml", dir.trim_end_matches(['/', '\\']));
        let p = pack::load(&path).map_err(|e| format!("{path}: {e}"))?;
        out.push_str(&format!("\n【{}】\n", p.pack.name));
        for node in plan_pack(0, &p) {
            match node {
                MenuNode::Item { label, .. } => out.push_str(&format!("  {label}\n")),
                MenuNode::Sub { title, items } => {
                    out.push_str(&format!("  {title}/  ({} 项)\n", items.len()));
                    for (l, _) in items {
                        out.push_str(&format!("      {l}\n"));
                    }
                }
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- 图标

/// 画电池图标，返回 (RGBA, 宽, 高)。GUI（Tauri）也能复用。
pub fn battery_rgba(pct: i64) -> (Vec<u8>, u32, u32) {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];
    draw_battery(&mut rgba, W, H, pct);
    (rgba, W as u32, H as u32)
}

pub fn battery_icon(pct: i64) -> Icon {
    let (rgba, w, h) = battery_rgba(pct);
    Icon::from_rgba(rgba, w, h).expect("icon")
}

fn draw_battery(rgba: &mut [u8], w: usize, h: usize, pct: i64) {
    let _ = (w, h);
    // 像素写入
    fn px(rgba: &mut [u8], x: usize, y: usize, c: (u8, u8, u8)) {
        let i = (y * 32 + x) * 4;
        rgba[i] = c.0;
        rgba[i + 1] = c.1;
        rgba[i + 2] = c.2;
        rgba[i + 3] = 255;
    }
    let outline = (45u8, 45u8, 45u8);
    let color = if pct < 0 {
        (150, 150, 150)
    } else if pct <= 20 {
        (220, 60, 60)
    } else if pct <= 50 {
        (230, 170, 40)
    } else {
        (60, 190, 90)
    };
    for y in 12..21 {
        for x in 28..31 {
            px(rgba, x, y, outline);
        }
    }
    for x in 2..29 {
        for y in [6usize, 7, 25, 26] {
            px(rgba, x, y, outline);
        }
    }
    for y in 6..=26 {
        for x in [2usize, 3, 27, 28] {
            px(rgba, x, y, outline);
        }
    }
    let max_fill = 24usize;
    let fill = if pct < 0 {
        0
    } else {
        ((pct.clamp(0, 100) as usize) * max_fill / 100).max(1)
    };
    for y in 8..25 {
        for x in 4..(4 + fill).min(28) {
            px(rgba, x, y, color);
        }
    }
}

// ---------------------------------------------------------------- App

struct App {
    tray: Option<TrayIcon>,
    packs: Vec<Arc<DevicePack>>,
    dirs: Vec<String>,
    values: listener::Values,
    actions: HashMap<String, Action>,
    status_item: Option<MenuItem>,
    icon_cap: Option<(usize, String)>,
    last_icon: i64,
}

impl App {
    fn new(opts: &TrayOptions) -> Result<Self, String> {
        let mut packs = Vec::new();
        for dir in &opts.pack_dirs {
            let path = format!("{}/device.toml", dir.trim_end_matches(['/', '\\']));
            packs.push(Arc::new(
                pack::load(&path).map_err(|e| format!("{path}: {e}"))?,
            ));
        }
        if packs.is_empty() {
            return Err("没有加载到任何设备包".into());
        }

        let mut icon_cap = None;
        'outer: for (i, p) in packs.iter().enumerate() {
            for (name, cap) in &p.capabilities {
                if cap.kind == "listen"
                    && cap.field.as_ref().and_then(|f| f.unit.as_deref()) == Some("%")
                {
                    icon_cap = Some((i, name.clone()));
                    break 'outer;
                }
            }
        }

        let values = listener::spawn_all(packs.clone());
        Ok(Self {
            tray: None,
            packs,
            dirs: opts.pack_dirs.clone(),
            values,
            actions: HashMap::new(),
            status_item: None,
            icon_cap,
            last_icon: -2,
        })
    }

    fn setup_tray(&mut self) {
        let menu = Menu::new();
        let status = MenuItem::new("状态 --", false, None);
        let _ = menu.append(&status);
        let _ = menu.append(&PredefinedMenuItem::separator());

        let mut actions: HashMap<String, Action> = HashMap::new();
        let mut n = 0usize;

        for (pi, p) in self.packs.iter().enumerate() {
            let pack_menu = Submenu::new(p.pack.name.clone(), true);
            for node in plan_pack(pi, p) {
                match node {
                    MenuNode::Item { label, action } => {
                        let id = format!("act:{n}");
                        n += 1;
                        actions.insert(id.clone(), action);
                        let _ = pack_menu.append(&MenuItem::with_id(id, label, true, None));
                    }
                    MenuNode::Sub { title, items } => {
                        let sub = Submenu::new(title, true);
                        for (label, action) in items {
                            let id = format!("act:{n}");
                            n += 1;
                            actions.insert(id.clone(), action);
                            let _ = sub.append(&MenuItem::with_id(id, label, true, None));
                        }
                        let _ = pack_menu.append(&sub);
                    }
                }
            }
            let _ = menu.append(&pack_menu);
        }

        let _ = menu.append(&PredefinedMenuItem::separator());

        #[cfg(windows)]
        {
            if crate::win_tray::is_promoted() != Some(true) {
                let id = format!("act:{n}");
                n += 1;
                actions.insert(id.clone(), Action::PromoteIcon);
                let _ = menu.append(&MenuItem::with_id(
                    id,
                    "固定到任务栏（从 ^ 溢出区移出）",
                    true,
                    None,
                ));
            }
        }

        let quit_id = format!("act:{n}");
        actions.insert(quit_id.clone(), Action::Quit);
        let _ = menu.append(&MenuItem::with_id(quit_id, "退出", true, None));

        self.actions = actions;

        match TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("CrossHid")
            .with_icon(battery_icon(-1))
            .with_menu_on_left_click(true)
            .build()
        {
            Ok(t) => {
                self.tray = Some(t);
                self.status_item = Some(status);
                eprintln!("[tray] 已创建：{} 个设备包", self.packs.len());
            }
            Err(e) => eprintln!("托盘创建失败: {e}"),
        }
    }

    fn refresh(&mut self) {
        let Some((pi, cname)) = self.icon_cap.clone() else {
            return;
        };
        let key = format!("{}:{}", self.packs[pi].pack.id, cname);
        let pct = self
            .values
            .lock()
            .ok()
            .and_then(|m| m.get(&key).copied())
            .unwrap_or(-1);
        if pct == self.last_icon {
            return;
        }
        self.last_icon = pct;

        if let Some(item) = &self.status_item {
            item.set_text(if pct < 0 {
                "状态 --".to_string()
            } else {
                format!("{} {}%", self.packs[pi].pack.name, pct)
            });
        }
        if let Some(t) = &self.tray {
            let _ = t.set_icon(Some(battery_icon(pct)));
            let _ = t.set_tooltip(Some(if pct < 0 {
                "CrossHid · 未知".to_string()
            } else {
                format!("{} {}%", self.packs[pi].pack.name, pct)
            }));
        }
    }

    fn on_menu(&mut self, id: &str, event_loop: &ActiveEventLoop) {
        let Some(action) = self.actions.get(id).cloned() else {
            return;
        };
        match action {
            Action::Quit => event_loop.exit(),
            Action::PromoteIcon => {
                let ok = crate::win_tray::promote_current_exe();
                eprintln!(
                    "[tray] 固定到任务栏: {}",
                    if ok {
                        "成功（下次启动生效）"
                    } else {
                        "失败"
                    }
                );
            }
            Action::Set { pack, cap, value } => {
                if let Some(dir) = self.dirs.get(pack).cloned() {
                    std::thread::spawn(move || {
                        let opts = device::SetOptions {
                            pack_dir: dir,
                            cap,
                            value,
                            yes: true,
                        };
                        let _ = device::run_set(&opts);
                    });
                }
            }
            Action::Frame { pack, cap, vars } => {
                if let Some(dir) = self.dirs.get(pack).cloned() {
                    std::thread::spawn(move || {
                        let _ = device::run_action(&dir, &cap, vars);
                    });
                }
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        _event: winit::event::WindowEvent,
    ) {
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: StartCause) {
        if cause == StartCause::Init {
            self.setup_tray();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            self.on_menu(ev.id.0.as_str(), event_loop);
        }
        self.refresh();
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(400),
        ));
    }
}

pub fn run(opts: TrayOptions) -> Result<(), String> {
    device::QUIET.store(true, Ordering::Relaxed);
    let mut app = App::new(&opts)?;
    let event_loop = EventLoop::new().map_err(|e| format!("事件循环创建失败: {e}"))?;
    event_loop.set_control_flow(ControlFlow::WaitUntil(
        Instant::now() + Duration::from_millis(400),
    ));
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("事件循环失败: {e}"))
}
