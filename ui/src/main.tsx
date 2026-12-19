import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import RemoteSession from "./components/RemoteSession";
import { applyLang } from "./i18n";
import { initServerSettings } from "./serverSettings";
import { applyAccent, applyTheme, loadSettings } from "./theme";
import "./styles.css";

// 先应用本地偏好，避免标题栏/页面在首帧闪一下默认主题
const initial = loadSettings();
applyTheme(initial.theme);
applyAccent(initial.accent);
applyLang(initial.lang);

const view = new URLSearchParams(location.search).get("view");
const isRemoteSession = view === "remote-session";

// 拉一次后端偏好（限速/托盘/剪贴板），失败就用默认值
if (!isRemoteSession) initServerSettings();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {isRemoteSession ? <RemoteSession /> : <App />}
  </React.StrictMode>
);
