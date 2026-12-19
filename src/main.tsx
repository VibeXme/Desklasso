import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { GameOverlay } from "./components/GameOverlay";
import { OVERLAY_LABEL } from "./lib/gameOverlay";
import { startLanguage } from "./lib/languages";

const label = (window as { __TAURI_INTERNALS__?: { metadata?: { currentWindow?: { label?: string } } } })
  .__TAURI_INTERNALS__?.metadata?.currentWindow?.label;

startLanguage();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {label === OVERLAY_LABEL ? <GameOverlay /> : <App />}
  </React.StrictMode>,
);
