/// <reference types="vitest/config" />
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, loadEnv, normalizePath, type Plugin } from "vite";

const REAL_API = normalizePath(fileURLToPath(new URL("src/api.ts", import.meta.url)));
const MOCK_API = normalizePath(fileURLToPath(new URL("src/mock/api.ts", import.meta.url)));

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

/** pdf.js loads CMaps, the standard fonts and its wasm decoders by file name from a folder: served
 * from the package in dev and copied into dist/pdfjs/ in a build, never from a CDN. */
const PDFJS = dirname(fileURLToPath(import.meta.resolve("pdfjs-dist/package.json")));
const PDFJS_DIRS = ["cmaps", "standard_fonts", "wasm", "iccs"];
const pdfjsAssets = (): Plugin => ({
  name: "uwudocs-pdfjs-assets",
  configureServer(server) {
    server.middlewares.use("/pdfjs/", (req, res, next) => {
      const [dir, file] = (req.url ?? "").split("?")[0]!.split("/").filter(Boolean);
      if (!dir || !file || !PDFJS_DIRS.includes(dir) || !readdirSync(join(PDFJS, dir)).includes(file)) return next();
      res.end(readFileSync(join(PDFJS, dir, file)));
    });
  },
  generateBundle() {
    for (const dir of PDFJS_DIRS)
      for (const file of readdirSync(join(PDFJS, dir)).filter((f) => !f.startsWith("quickjs")))
        this.emitFile({ type: "asset", fileName: `pdfjs/${dir}/${file}`, source: readFileSync(join(PDFJS, dir, file)) });
  },
});

/**
 * Served by the UwUDocs server at `/`. `pnpm dev` passes `/api` to the server named in
 * UWUDOCS_DEV_SERVER (.env.local), e.g. http://127.0.0.1:8080. `pnpm dev:mock` runs without a server.
 */
export default defineConfig(({ mode }) => {
  const server = loadEnv(mode, process.cwd(), "").UWUDOCS_DEV_SERVER;
  return {
    plugins: [react(), tailwindcss(), pdfjsAssets(), ...(mode === "mock" ? [mockApi()] : [])],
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
