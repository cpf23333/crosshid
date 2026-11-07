//! 最小 demo guest：零 import，画一个矩形 + 一行文字 + 一个 action。
//!
//! 构建：cargo build -p crosshid-chdl --example demo --target wasm32-unknown-unknown
//! 宿主会从返回的 output header 读取 display list / actions。

use chdl::{Align, Builder};

const RESERVED: usize = 4096;
const HEAP_LEN: usize = 65536;
static mut HEAP: [u8; HEAP_LEN] = [0u8; HEAP_LEN];
static mut NEXT: usize = RESERVED;

#[no_mangle]
pub extern "C" fn alloc(size: u32) -> u32 {
    unsafe {
        let p = NEXT;
        NEXT = (p + size as usize + 7) & !7usize;
        assert!(NEXT <= HEAP_LEN, "demo heap exhausted");
        p as u32
    }
}

#[no_mangle]
pub extern "C" fn render(_events_ptr: u32, _events_len: u32) -> u32 {
    let (dl, actions) = Builder::new(200.0, 100.0)
        .rect(4.0, 4.0, 192.0, 92.0, 10.0, 0x202020ff)
        .text(12.0, 34.0, 16.0, 0xffff_ffff, Align::Left, 0.0, "CHDL demo")
        .action(1, 1)
        .finish();

    assert!(
        20 + dl.len() + actions.len() <= RESERVED,
        "demo output too big"
    );
    unsafe {
        let base = core::ptr::addr_of_mut!(HEAP) as *mut u8;
        let base_addr = base as u32;
        let mut header = [0u8; chdl::OUTPUT_HEADER_LEN];
        chdl::write_header(
            &mut header,
            0,
            base_addr + 20,
            dl.len() as u32,
            base_addr + 20 + dl.len() as u32,
            actions.len() as u32,
        );
        core::ptr::copy_nonoverlapping(header.as_ptr(), base, header.len());
        core::ptr::copy_nonoverlapping(dl.as_ptr(), base.add(20), dl.len());
        core::ptr::copy_nonoverlapping(actions.as_ptr(), base.add(20 + dl.len()), actions.len());
        base_addr
    }
}

fn main() {}
