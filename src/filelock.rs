//! 极简跨平台文件锁：防止多实例同时写 `state.toml` / `settings.toml`。
//!
//! 为什么不用 crate：只需要"互斥 + 超时 + 陈旧锁可抢"，用
//! `create_new`（原子创建）就够了，不引入依赖。
//!
//! 语义：
//! * 锁文件是 `<目标文件>.lock`，内容是 `pid 时间戳(ms)`；
//! * 拿不到锁就重试，超过 `timeout` 返回错误（调用方决定"放弃写入"还是"硬写"）；
//! * 锁文件超过 [`STALE_MS`] 未被释放视为陈旧（进程崩溃遗留），可抢占。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 陈旧阈值：正常写入是毫秒级，超过这个时间还挂着基本是崩溃遗留。
const STALE_MS: u128 = 10_000;

#[derive(Debug)]
pub struct FileLock {
    path: PathBuf,
}

impl FileLock {
    /// 获取锁。`target` 是要保护的文件（锁文件名由它派生）。
    pub fn acquire(target: &Path, timeout: Duration) -> Result<FileLock, String> {
        let path = lock_path(target);
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let deadline = SystemTime::now() + timeout;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut f) => {
                    let _ = writeln!(f, "{} {}", std::process::id(), now_ms());
                    return Ok(FileLock { path });
                }
                Err(_) => {
                    if is_stale(&path) {
                        let _ = fs::remove_file(&path);
                        continue;
                    }
                    if SystemTime::now() >= deadline {
                        return Err(format!("文件被其它实例占用: {}", target.display()));
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_path(target: &Path) -> PathBuf {
    let mut s = target.as_os_str().to_os_string();
    s.push(".lock");
    PathBuf::from(s)
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/// 锁文件是否存在且已过期。
fn is_stale(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let Some(ts) = text
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u128>().ok())
    else {
        // 内容还没写全（刚被别人创建）→ 不算陈旧，再等一会
        return false;
    };
    now_ms().saturating_sub(ts) > STALE_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("crosshid-lock-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.join("target.toml")
    }

    /// 同一文件第二次加锁会超时失败；释放后可以再拿。
    #[test]
    fn second_acquire_times_out_then_succeeds_after_drop() {
        let target = tmp("exclusive");
        let first = FileLock::acquire(&target, Duration::from_millis(100)).unwrap();
        let err = FileLock::acquire(&target, Duration::from_millis(60)).unwrap_err();
        assert!(err.contains("占用"), "应提示被占用: {err}");
        drop(first);
        let again = FileLock::acquire(&target, Duration::from_millis(200));
        assert!(again.is_ok(), "释放后应能再拿到锁");
    }

    /// 陈旧锁（时间戳很旧）可以被抢占。
    #[test]
    fn stale_lock_can_be_taken_over() {
        let target = tmp("stale");
        let lp = lock_path(&target);
        fs::write(
            &lp,
            format!("999 {}", now_ms().saturating_sub(STALE_MS + 5_000)),
        )
        .unwrap();
        let lock = FileLock::acquire(&target, Duration::from_millis(200));
        assert!(lock.is_ok(), "陈旧锁应被抢占");
        drop(lock);
        assert!(!lp.exists(), "释放后锁文件应删除");
    }

    /// 不同目标文件互不影响。
    #[test]
    fn different_targets_do_not_block() {
        let a = tmp("a-target");
        let b = tmp("b-target");
        let _la = FileLock::acquire(&a, Duration::from_millis(100)).unwrap();
        let lb = FileLock::acquire(&b, Duration::from_millis(100));
        assert!(lb.is_ok());
    }
}
