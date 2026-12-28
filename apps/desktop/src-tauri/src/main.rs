// 发布模式下阻止额外的控制台窗口（Windows），勿删
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    enterprise_agent_lib::run()
}
