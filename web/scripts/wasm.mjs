// Builds crates/uwudocs-wasm and generates its JS bindings into src/wasm.
// Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the crate's wasm-bindgen version.
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
// Not stripped: wasm-bindgen reads the enabled Wasm features from a custom section.
const env = { ...process.env, CARGO_PROFILE_RELEASE_STRIP: "false" };
const run = (cmd, args) => execFileSync(cmd, args, { cwd: root, stdio: "inherit", env });
run("cargo", ["build", "--locked", "--release", "--target", "wasm32-unknown-unknown", "-p", "uwudocs-wasm"]);
run("wasm-bindgen", [
  "--target", "web",
  "--out-dir", "web/src/wasm",
  "target/wasm32-unknown-unknown/release/uwudocs_wasm.wasm",
]);
