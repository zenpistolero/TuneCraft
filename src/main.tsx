import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { applyTheme, normalizeTheme } from "./theme";

applyTheme(normalizeTheme(localStorage.getItem("tc.theme")));

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
