import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { tanstackRouter } from "@tanstack/router-plugin/vite";
import path from "node:path";

// Dev: web ở 5173 (mở cho cả máy khác trong LAN), gọi /api qua proxy sang server Rust (4100).
// Server Rust vẫn chỉ nghe 127.0.0.1: máy khác đi qua Vite, không gọi thẳng server.
// Production: `npm run build` → web/dist, server Rust phục vụ trực tiếp.
export default defineConfig({
  plugins: [
    tanstackRouter({ target: "react", autoCodeSplitting: true }),
    react(),
    tailwindcss(),
  ],
  resolve: {
    alias: { "@": path.resolve(import.meta.dirname, "src") },
  },
  server: {
    host: true, // nghe mọi địa chỉ (0.0.0.0) → máy khác cùng LAN vào http://<IP máy dev>:5173
    port: 5173,
    strictPort: true,
    proxy: {
      "/api": { target: "http://127.0.0.1:4100", changeOrigin: false },
    },
  },
});
