// `npm run dev`: bật Postgres (docker) → chạy server Rust (4100) + web Vite (5173) cùng lúc.
// Ctrl+C dừng cả hai. Sửa code Rust thì Ctrl+C rồi chạy lại (Vite tự nạp lại phía web).
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { networkInterfaces } from "node:os";

const root = new URL("..", import.meta.url);
const opts = { cwd: root, shell: process.platform === "win32" };

if (!existsSync(new URL(".env", root))) {
  // Khoá mã hoá key lưu DB: sinh ngẫu nhiên riêng cho máy này (không bao giờ commit).
  const key = `1:${randomBytes(32).toString("base64")}`;
  const env = readFileSync(new URL(".env.example", root), "utf8").replace(
    /^TOKEN_ENCRYPTION_KEYS=$/m,
    `TOKEN_ENCRYPTION_KEYS=${key}`,
  );
  writeFileSync(new URL(".env", root), env);
  console.log("[dev] chưa có .env → đã tạo từ .env.example (kèm khoá mã hoá ngẫu nhiên)");
}
if (!existsSync(new URL("web/node_modules", root))) {
  console.log("[dev] cài thư viện web…");
  if (spawnSync("npm", ["--prefix", "web", "install"], { ...opts, stdio: "inherit" }).status !== 0) process.exit(1);
}

console.log("[dev] bật Postgres…");
if (spawnSync("docker", ["compose", "up", "-d", "--wait", "db"], { ...opts, stdio: "inherit" }).status !== 0) {
  console.error("[dev] không bật được Postgres — Docker Desktop đã chạy chưa?");
  process.exit(1);
}

const children = [];
function run(name, cmd, args, color) {
  const child = spawn(cmd, args, { ...opts, stdio: ["ignore", "pipe", "pipe"] });
  const tag = `\x1b[${color}m[${name}]\x1b[0m `;
  const pipe = (stream, out) => {
    let buf = "";
    stream.on("data", (chunk) => {
      buf += chunk;
      const lines = buf.split(/\r?\n/);
      buf = lines.pop();
      for (const line of lines) out.write(tag + line + "\n");
    });
  };
  pipe(child.stdout, process.stdout);
  pipe(child.stderr, process.stderr);
  child.on("exit", (code) => {
    console.log(`${tag}dừng (mã ${code})`);
    stopAll(code ?? 1);
  });
  children.push(child);
}

let stopping = false;
function stopAll(code = 0) {
  if (stopping) return;
  stopping = true;
  for (const c of children) {
    if (c.exitCode !== null) continue;
    // Windows: kill cả cây tiến trình (cargo → crewmate-server, npm → vite).
    if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(c.pid), "/T", "/F"], { stdio: "ignore" });
    else c.kill("SIGINT");
  }
  process.exit(code);
}
process.on("SIGINT", () => stopAll(0));
process.on("SIGTERM", () => stopAll(0));

run("server", "cargo", ["run", "-p", "crewmate-server"], "36");
run("web", "npm", ["--prefix", "web", "run", "dev"], "35");
// Bỏ card mạng ảo (WSL / Hyper-V / Docker / VirtualBox): máy khác trong LAN không tới được.
const lan = Object.entries(networkInterfaces())
  .filter(([name]) => !/vEthernet|WSL|Docker|VirtualBox|VMware|Loopback/i.test(name))
  .flatMap(([, addrs]) => addrs ?? [])
  .filter((a) => a.family === "IPv4" && !a.internal)
  .map((a) => `http://${a.address}:5173`);
console.log("[dev] mở http://localhost:5173 (API: http://127.0.0.1:4100/api/health)");
if (lan.length) console.log(`[dev] máy khác cùng LAN: ${lan.join(" hoặc ")}`);
