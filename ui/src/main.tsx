import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { initServerSettings } from "./serverSettings";
import "./styles.css";

// 拉一次后端偏好（限速/托盘/剪贴板），失败就用默认值
initServerSettings();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);