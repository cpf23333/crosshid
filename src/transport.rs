//! 传输层抽象。
//!
//! 执行引擎不关心字节怎么送到设备——它只调 `send` / `recv`。
//! 目前有两种实现：
//!
//! * [`ReplayTransport`]：**对着抓包回放**。不碰硬件，用来验证
//!   "引擎跑出来的流量 == 官方驱动的真实流量"。这是引擎的安全网。
//! * （后续）`HidTransport`：hidapi 实现，三平台。
//!
//! ## 两个关键设计
//!
//! ### 1. 应答成组绑定到命令
//!
//! 官方驱动的一次请求，应答可能有多帧（雷柏先回 0x02 处理中、再回 0x01 完成）。
//! 这些应答必须绑定到发起它的命令，**不能放全局队列**——实测踩过：
//! 读 DPI 列表却拿到了 CFG1 配置块的应答，因为全局队列按到达顺序弹。
//!
//! ### 2. `send` 用搜索匹配而不是顺序匹配
//!
//! 引擎按设备包的能力顺序执行，抓包按官方驱动的真实时序，两者顺序通常不同
//! （官方可能先握手、中间穿插心跳）。所以 `send` 在剩余命令组里**搜索**
//! 完全相同的帧：找到 = 字节正确；找不到 = 真的不一致。

use std::collections::VecDeque;

pub trait Transport {
    fn send(&mut self, frame: &[u8]) -> Result<(), String>;
    /// 返回 None 表示当前请求已经没有更多应答。
    fn recv(&mut self, timeout_ms: u32) -> Result<Option<Vec<u8>>, String>;
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

type Group = (Vec<u8>, VecDeque<Vec<u8>>);

/// 回放传输：命令帧与应答帧都来自抓包，成组绑定。
pub struct ReplayTransport {
    groups: Vec<Group>,
    cursor: usize,
    /// 当前请求剩余的应答
    current: VecDeque<Vec<u8>>,
    pub mismatches: Vec<String>,
    pub sent: usize,
    pub received: usize,
}

impl ReplayTransport {
    pub fn new(groups: Vec<(Vec<u8>, Vec<Vec<u8>>)>) -> Self {
        Self {
            groups: groups
                .into_iter()
                .map(|(c, r)| (c, r.into()))
                .collect(),
            cursor: 0,
            current: VecDeque::new(),
            mismatches: Vec::new(),
            sent: 0,
            received: 0,
        }
    }
}

impl Transport for ReplayTransport {
    fn send(&mut self, frame: &[u8]) -> Result<(), String> {
        self.sent += 1;
        let found = self.groups[self.cursor..]
            .iter()
            .position(|(c, _)| c.as_slice() == frame)
            .map(|p| p + self.cursor);

        match found {
            Some(pos) => {
                self.cursor = pos + 1;
                self.current = self.groups[pos].1.clone();
                Ok(())
            }
            None => {
                let near = self.groups.get(self.cursor).map(|(c, _)| c);
                self.mismatches.push(match near {
                    Some(n) => format!(
                        "第 {} 条命令在抓包里找不到\n   引擎: {}\n   抓包: {}",
                        self.sent,
                        hex(frame),
                        hex(n)
                    ),
                    None => format!("第 {} 条命令在抓包里找不到（已到末尾）", self.sent),
                });
                self.current.clear();
                Ok(())
            }
        }
    }

    fn recv(&mut self, _timeout_ms: u32) -> Result<Option<Vec<u8>>, String> {
        match self.current.pop_front() {
            Some(r) => {
                self.received += 1;
                Ok(Some(r))
            }
            None => Ok(None),
        }
    }
}
