#ifndef CHDL_H
#define CHDL_H

/*
 * CHDL v1 C ABI（guest 侧）。
 *
 * guest 是纯 wasm、零 import：宿主把 events blob 写进 guest 内存，调用
 * render()，然后从返回的 output header 读取 display list / actions。
 *
 * 内存布局（小端）：
 *   display list header（24 字节）:
 *     u32 magic "CHDL"; u16 version; u16 flags;
 *     u32 cmd_count; u32 str_bytes; u32 cmd_offset; u32 str_offset;
 *   command: u16 op; u16 payload_len; payload...
 *   output header（20 字节）:
 *     u32 status; u32 dl_ptr; u32 dl_len; u32 actions_ptr; u32 actions_len;
 *   action: u32 id; i64 value;
 */

#include <stdint.h>

#define CHDL_VERSION 1u
#define CHDL_HEADER_LEN 24u
#define CHDL_OUTPUT_HEADER_LEN 20u

enum {
  CHDL_OP_RECT = 0x01,
  CHDL_OP_CIRCLE = 0x02,
  CHDL_OP_ARC = 0x03,
  CHDL_OP_LINE = 0x04,
  CHDL_OP_TEXT = 0x05,
  CHDL_OP_CLIP_PUSH = 0x06,
  CHDL_OP_CLIP_POP = 0x07,
  CHDL_OP_RAW = 0x08
};

enum {
  CHDL_ALIGN_LEFT = 0,
  CHDL_ALIGN_CENTER = 1,
  CHDL_ALIGN_RIGHT = 2,
  CHDL_FLAG_WRAP = 1u << 2
};

#define CHDL_MAGIC 0x4C444843u /* "CHDL" little-endian */

/* guest 必须导出的三个符号（名字固定）。 */
uint32_t alloc(uint32_t size);
uint32_t render(uint32_t events_ptr, uint32_t events_len);

#endif /* CHDL_H */
