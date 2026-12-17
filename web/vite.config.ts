/// <reference types="vitest/config" />
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig, loadEnv, type Plugin } from "vite";

const REAL_API = fileURLToPath(new URL("src/api.ts", import.meta.url));
const MOCK_API = fileURLToPath(new URL("src/mock/api.ts", import.meta.url));

/** `pnpm dev:mock`: made-up documents instead of the server, for looking at the screens. Never in a build. */
const mockApi = (): Plugin => ({
  name: "uwudocs-mock-api",
  apply: "serve",
  enforce: "pre",
  async resolveId(source, importer, options) {
    if (!importer || importer === MOCK_API || !/(^|\/)api(\.ts)?$/.test(source)) return null;
    const hit = await this.resolve(source, importer, { ...options, skipSelf: true });
    return hit?.id === REAL_API ? MOCK_API : null;
  },
});

/**
 * Served by the UwUDocs server at `/`. `pnpm dev` passes `/api` to the server named in
 * UWUDOCS_DEV_SERVER (.env.local), e.g. http://127.0.0.1:8080. `pnpm dev:mock` runs without a server.
 */
export default defineConfig(({ mode }) => {
  const server = loadEnv(mode, process.cwd(), "").UWUDOCS_DEV_SERVER;
  return {
    plugins: [react(), tailwindcss(), ...(mode === "mock" ? [mockApi()] : [])],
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
