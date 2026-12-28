import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";
import {invoke} from "@tauri-apps/api/core";
import {startDesktopCheck} from "./startupCheck";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);

void startDesktopCheck(
  ()=>invoke("trial_ui_check",{phase:0}),
  async()=>(await import("./desktopCheck")).verifyDesktop()
).catch(()=>console.warn("未启动隔离的界面验收。"));
