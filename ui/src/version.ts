/**
 * 界面显示用的版本号。
 *
 * 唯一来源是 ui/package.json 的 version 字段（发布时与根 Cargo.toml、
 * tauri.conf.json 一起对齐）。以前这里在侧栏里硬编码 "0.7.3"，改版后忘了同步，
 * 装好的 0.8.0 界面上还写着旧版本号 —— 所以改成构建期读取，避免再漏。
 */
import pkg from "../package.json";

export const APP_VERSION: string = pkg.version;