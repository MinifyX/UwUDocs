/// <reference types="vitest/config" />
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, loadEnv } from "vite";

/**
 * Served by the UwUDocs server at `/`. `pnpm dev` passes `/api` to the server named in
 * UWUDOCS_DEV_SERVER (.env.local), e.g. http://127.0.0.1:8080.
 */
export default defineConfig(({ mode }) => {
  const server = loadEnv(mode, process.cwd(), "").UWUDOCS_DEV_SERVER;
  return {
    plugins: [react(), tailwindcss()],
    server: { port: 1450, strictPort: true, proxy: server ? { "/api": server } : undefined },
    build: {
      target: "es2022",
      sourcemap: false,
      // The server's policy allows fonts only from 'self': keep every font a file.
      assetsInlineLimit: (file) => (file.endsWith(".woff2") ? false : undefined),
    },
    test: { environment: "node", include: ["src/**/*.test.ts"] },
  };
});
