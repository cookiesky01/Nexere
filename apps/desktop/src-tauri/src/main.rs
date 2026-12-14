// 发布版不要弹控制台窗口（Windows）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    nexere_desktop_lib::run()
}
