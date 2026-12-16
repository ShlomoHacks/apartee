// UI preview with a mocked backend, for design work without the Tauri app.
// Run `bun run dev` and open http://localhost:1420/dev/preview.html?screen=project
// Screens: setup, home, project, live, recording, settings (add &section=calls or &section=ai), copilot
import "./mocks";
import ReactDOM from "react-dom/client";
import App from "../src/App";
import { SettingsWindow } from "../src/SettingsView";
import { CopilotWindow } from "../src/Copilot";
import { CallCardWindow } from "../src/CallCard";
import "../src/App.css";
import { watchAppearance } from "../src/i18n";

watchAppearance();

const screen = new URLSearchParams(location.search).get("screen");
ReactDOM.createRoot(document.getElementById("root")!).render(
  screen === "settings" || screen?.startsWith("settings-") ? <SettingsWindow /> : screen === "copilot" ? <CopilotWindow /> : screen?.startsWith("callcard") ? <CallCardWindow /> : <App />,
);
