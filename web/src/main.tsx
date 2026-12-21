import "./app.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";

// The server was updated while this page was open: the files it wants to load next are gone. The page of the
// new version has them; once only, in case something else is wrong.
addEventListener("vite:preloadError", () => {
  const last = Number(sessionStorage.getItem("uwudocs.reloaded") ?? 0);
  if (Date.now() - last < 60_000) return;
  sessionStorage.setItem("uwudocs.reloaded", String(Date.now()));
  location.reload();
});

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
