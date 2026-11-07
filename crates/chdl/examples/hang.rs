//! 死循环 guest：验证宿主 100ms 超时 + terminate。

#[no_mangle]
pub extern "C" fn alloc(_size: u32) -> u32 {
    0
}

#[no_mangle]
pub extern "C" fn render(_events_ptr: u32, _events_len: u32) -> u32 {
    loop {
        core::hint::spin_loop();
    }
}

fn main() {}
