fn main() {
    tauri_build::build();

    // 前端资源是编译期嵌入的（frontendDist: ./ui）。cargo 默认不知道 ui/ 变了，
    // 只改 HTML/CSS/JS 时 lib 不会重编，界面就会"改了没生效"——这个坑踩过一次。
    println!("cargo:rerun-if-changed=ui");
}
