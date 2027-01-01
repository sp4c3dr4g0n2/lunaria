import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react({ jsxImportSource: "~t" })],
  resolve: { alias: { "~t": fileURLToPath(new URL("./src/t", import.meta.url)) } },
  clearScreen: false,
  build: { target: "es2022", chunkSizeWarningLimit: 1500 },
  // The proxy reaches the development bridge (cargo run --example bridge); the packaged app never uses it.
  server: { port: 5173, strictPort: true, watch: { ignored: ["**/src-tauri/**"] }, proxy: { "/api": "http://127.0.0.1:8799" } },
});
