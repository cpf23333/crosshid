//! CHDL guest SDK 的编码测试：wire format 以这里为准（spec §4.2）。

use chdl::{Align, Builder, Events, Pointer};

#[test]
fn encodes_header_and_rect() {
    let (dl, actions) = Builder::new(180.0, 96.0)
        .rect(0.0, 0.0, 180.0, 96.0, 8.0, 0x1122_3344)
        .finish();

    assert_eq!(&dl[0..4], b"CHDL");
    assert_eq!(u16::from_le_bytes([dl[4], dl[5]]), 1);
    assert_eq!(u32::from_le_bytes([dl[8], dl[9], dl[10], dl[11]]), 1);
    // 命令从 24 开始：op(u16) + len(u16)
    assert_eq!(u16::from_le_bytes([dl[24], dl[25]]), 0x01);
    assert_eq!(u16::from_le_bytes([dl[26], dl[27]]), 24);
    assert!(actions.is_empty(), "没有 action 时 actions 应为空");
}

#[test]
fn encodes_text_offsets_and_align() {
    let (dl, _) = Builder::new(180.0, 96.0)
        .text(8.0, 20.0, 14.0, 0xffff_ffff, Align::Center, 0.0, "DPI")
        .finish();

    assert_eq!(u16::from_le_bytes([dl[24], dl[25]]), 0x05);
    // payload: x,y,size (f32) + color (u32) + flags (u16) + str_off (u32) + str_len (u32) + wrap (f32)
    let payload = 28;
    assert_eq!(u16::from_le_bytes([dl[payload + 16], dl[payload + 17]]), 1);
    let str_off = u32::from_le_bytes([
        dl[payload + 18],
        dl[payload + 19],
        dl[payload + 20],
        dl[payload + 21],
    ]) as usize;
    let str_len = u32::from_le_bytes([
        dl[payload + 22],
        dl[payload + 23],
        dl[payload + 24],
        dl[payload + 25],
    ]) as usize;
    assert_eq!(&dl[str_off..str_off + str_len], b"DPI");
}

#[test]
fn text_offsets_survive_later_commands() {
    let (dl, _) = Builder::new(180.0, 96.0)
        .text(8.0, 20.0, 14.0, 0xffff_ffff, Align::Left, 0.0, "AA")
        .rect(0.0, 0.0, 10.0, 10.0, 0.0, 0xff00_00ff)
        .text(8.0, 40.0, 14.0, 0xffff_ffff, Align::Left, 0.0, "BBBB")
        .finish();

    let mut found = Vec::new();
    let cmd_count = u32::from_le_bytes([dl[8], dl[9], dl[10], dl[11]]) as usize;
    let mut p = 24usize;
    for _ in 0..cmd_count {
        let op = u16::from_le_bytes([dl[p], dl[p + 1]]);
        let len = u16::from_le_bytes([dl[p + 2], dl[p + 3]]) as usize;
        if op == 0x05 {
            let q = p + 4;
            let off = u32::from_le_bytes([dl[q + 18], dl[q + 19], dl[q + 20], dl[q + 21]]) as usize;
            let n = u32::from_le_bytes([dl[q + 22], dl[q + 23], dl[q + 24], dl[q + 25]]) as usize;
            found.push(String::from_utf8(dl[off..off + n].to_vec()).unwrap());
        }
        p += 4 + len;
    }
    assert_eq!(found, vec!["AA", "BBBB"]);
}

#[test]
fn encodes_actions_separately() {
    let (dl, actions) = Builder::new(180.0, 96.0).action(7, 42).finish();

    assert_eq!(u32::from_le_bytes([dl[8], dl[9], dl[10], dl[11]]), 0);
    assert_eq!(actions.len(), 12);
    assert_eq!(u32::from_le_bytes(actions[0..4].try_into().unwrap()), 7);
    assert_eq!(i64::from_le_bytes(actions[4..12].try_into().unwrap()), 42);
}

#[test]
fn encodes_events_layout() {
    let ev = chdl::encode_events(&Events {
        now_ms: 123,
        w: 180.0,
        h: 96.0,
        dpr: 2.0,
        state: vec![1, 2],
        pointer: vec![Pointer {
            kind: 1,
            x: 5.0,
            y: 6.0,
            button: 0,
            wheel: 0.0,
        }],
    });

    assert_eq!(ev[0], 1);
    assert_eq!(u32::from_le_bytes(ev[1..5].try_into().unwrap()), 123);
    assert_eq!(f32::from_le_bytes(ev[5..9].try_into().unwrap()), 180.0);
    assert_eq!(u32::from_le_bytes(ev[17..21].try_into().unwrap()), 2);
    assert_eq!(&ev[21..23], &[1, 2]);
    assert_eq!(u32::from_le_bytes(ev[23..27].try_into().unwrap()), 1);
}

#[test]
fn writes_output_header() {
    let mut mem = [0u8; 20];
    chdl::write_header(&mut mem, 0, 100, 200, 300, 400);
    assert_eq!(u32::from_le_bytes(mem[0..4].try_into().unwrap()), 0);
    assert_eq!(u32::from_le_bytes(mem[4..8].try_into().unwrap()), 100);
    assert_eq!(u32::from_le_bytes(mem[8..12].try_into().unwrap()), 200);
    assert_eq!(u32::from_le_bytes(mem[12..16].try_into().unwrap()), 300);
    assert_eq!(u32::from_le_bytes(mem[16..20].try_into().unwrap()), 400);
}
