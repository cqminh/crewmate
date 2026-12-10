// `npm run tunnel`: mở địa chỉ https công khai (Cloudflare quick tunnel) vào server dev (cổng 4100)
// để Zernio gửi tin về được. Tự ghi `PUBLIC_BASE_URL` vào `.env`; Ctrl+C → tắt tunnel, trả lại giá trị cũ.
// Địa chỉ đổi mỗi lần chạy → sau khi có địa chỉ mới phải chạy lại `npm run dev` (server tự đăng ký webhook lại).
import { spawn, spawnSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";

const root = new URL("..", import.meta.url);
const envFile = new URL(".env", root);
const shell = process.platform === "win32";

if (!existsSync(envFile)) {
  console.error("[tunnel] chưa có .env → chạy `npm run dev` một lần trước.");
  process.exit(1);
}
if (spawnSync("cloudflared", ["--version"], { shell, stdio: "ignore" }).status !== 0) {
  console.error("[tunnel] chưa cài cloudflared. Windows: winget install --id Cloudflare.cloudflared");
  console.error("         macOS: brew install cloudflared — rồi mở lại terminal.");
  process.exit(1);
}

const LINE = /^PUBLIC_BASE_URL=(.*)$/m;
const original = readFileSync(envFile, "utf8").match(LINE)?.[1];

function setPublicUrl(value) {
  const env = readFileSync(envFile, "utf8");
  const line = `PUBLIC_BASE_URL=${value}`;
  const next = LINE.test(env) ? env.replace(LINE, line) : `${env.replace(/\s*$/, "\n")}${line}\n`;
  writeFileSync(envFile, next);
}

const child = spawn("cloudflared", ["tunnel", "--no-autoupdate", "--url", "http://127.0.0.1:4100"], {
  shell,
  stdio: ["ignore", "pipe", "pipe"],
});

let url = null;
let buf = "";
const onData = (chunk) => {
  buf += chunk;
  const lines = buf.split(/\r?\n/);
  buf = lines.pop();
  for (const line of lines) {
    if (/\b(ERR|error)\b/i.test(line)) console.error(`[tunnel] ${line}`);
    const found = !url && line.match(/https:\/\/[a-z0-9-]+\.trycloudflare\.com/);
    if (found) {
      url = found[0];
      setPublicUrl(url);
      console.log(`\n[tunnel] địa chỉ công khai: ${url}`);
      console.log(`[tunnel] đã ghi vào .env: PUBLIC_BASE_URL=${url}`);
      console.log("[tunnel] → chạy lại `npm run dev` (Ctrl+C rồi chạy lại) để server đăng ký nhận tin với Zernio.");
      console.log("[tunnel] giữ cửa sổ này mở; Ctrl+C để tắt tunnel (trả lại PUBLIC_BASE_URL cũ).\n");
    }
  }
};
child.stdout.on("data", onData);
child.stderr.on("data", onData);
console.log("[tunnel] đang mở tunnel tới http://127.0.0.1:4100 …");

let stopping = false;
function stop(code) {
  if (stopping) return;
  stopping = true;
  if (url) {
    setPublicUrl(original ?? "");
    console.log(`[tunnel] đã trả lại PUBLIC_BASE_URL=${original ?? ""} — chạy lại \`npm run dev\` cho server nhận.`);
  }
  if (child.exitCode === null) {
    if (shell) spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore" });
    else child.kill("SIGINT");
  }
  process.exit(code);
}
child.on("exit", (code) => {
  if (!stopping) console.error(`[tunnel] cloudflared dừng (mã ${code})`);
  stop(code ?? 1);
});
process.on("SIGINT", () => stop(0));
process.on("SIGTERM", () => stop(0));
