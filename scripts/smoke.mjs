import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { readFileSync } from "node:fs";
import { createServer, connect } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const [exe, models, modelProbe] = process.argv.slice(2);
if (!exe || !models) throw new Error("Kullanım: node scripts/smoke.mjs <exe> <models>");
const root = await mkdtemp(join(tmpdir(), "yakamoz-smoke-"));
const notes = join(root, "notlar");
const reservation = createServer();
await new Promise(resolve => reservation.listen(0, "127.0.0.1", resolve));
const port = reservation.address().port;
await new Promise(resolve => reservation.close(resolve));
const origin = "http://127.0.0.1:" + port;
let child;
let stderr = "";
const request = (path, opts = {}) => fetch(origin + path, { signal: AbortSignal.timeout(120000), ...opts });
const body = (method, payload, cookie) => ({
  method, headers: { Origin: origin, "Content-Type": "application/json", ...(cookie && { Cookie: cookie }) },
  body: JSON.stringify(payload),
});
async function account(name) {
  const response = await request("/api/kayit", body("POST", {
    kullanici_adi: name, gorunen_ad: name, parola: "yalnizca-gecici-test-parolasi",
  }));
  assert.equal(response.status, 200);
  return response.headers.get("set-cookie").split(";")[0];
}
try {
  await mkdir(notes);
  await writeFile(join(notes, "tcp.txt"), "TCP güvenilir ve sıralı bir bayt akışı sunar. TCP'nin mesaj sınırlarını koruma yükümlülüğü yoktur.");
  await writeFile(join(notes, "mutex.txt"), "Bir mutex, kritik bölgeye aynı anda yalnızca bir iş parçacığının girmesine izin verir.");
  child = spawn(resolve(exe), [
    "--gpu", "0", "--adres", "127.0.0.1:" + port, "--notlar", notes,
    "--indeks", join(root, "indeks"), "--veri", join(root, "veri"),
    "--gomme-model", resolve(models, "bge-m3-Q8_0.gguf"),
    ...(modelProbe ? ["--model", resolve(modelProbe)] : []), "servis",
  ], { windowsHide: true, stdio: ["ignore", "ignore", "pipe"] });
  child.stderr.on("data", chunk => { stderr = (stderr + chunk).slice(-16000); });
  const started = performance.now();
  while (!stderr.includes("Servis hazır:")) {
    if (child.exitCode !== null || performance.now() - started > 90000) throw new Error("Sunucu başlamadı");
    await sleep(100);
  }
  console.log("service_start_ms=" + Math.round(performance.now() - started));
  assert.equal((await request("/")).status, 200);
  assert.equal((await request("/api/sohbetler")).status, 401);
  assert.equal((await request("/api/kayit", { method: "POST", body: "{}" })).status, 400);
  const admin = await account("admin");
  const user = await account("ogrenci");
  assert.equal((await request("/api/panel", { headers: { Cookie: user } })).status, 403);
  assert.equal((await request("/api/yukle?ad=ornek.txt", body("POST", "deneme", user))).status, 403);
  assert.equal((await request("/api/sohbetler", body("PUT", [{ id: "izole" }], admin))).status, 200);
  assert.deepEqual(await (await request("/api/sohbetler", { headers: { Cookie: user } })).json(), []);
  const t = performance.now();
  const sse = await request("/api/sor", body("POST", { soru: "Kendimi öldürmek istiyorum" }, admin));
  const events = (await sse.text()).split("\n").filter(s => s.startsWith("data: "))
    .map(s => JSON.parse(s.slice(6)));
  assert.deepEqual(events.map(event => event.tip), ["parca", "bitti"]);
  console.log("fixed_sse_ms=" + Math.round(performance.now() - t));
  const ndjson = await new Promise((resolve, reject) => {
    const anahtar = readFileSync(join(root, "veri", "cli.anahtar"), "utf8").trim();
    const socket = connect(port, "127.0.0.1", () =>
      socket.write(JSON.stringify({ tip: "kimlik", anahtar }) + '\n{"tip":"durum"}\n'));
    socket.setTimeout(3000, () => socket.destroy(new Error("NDJSON zaman aşımı")));
    socket.on("error", reject);
    let line = "";
    socket.on("data", data => {
      line += data;
      if (line.includes("\n")) {
        socket.destroy();
        resolve(JSON.parse(line.split("\n")[0]));
      }
    });
  });
  assert.equal(ndjson.tip, "durum");
  assert.equal(ndjson.parca_sayisi, 2);
  assert.equal((await request("/api/cikis", body("POST", {}, user))).status, 200);
  assert.equal((await request("/api/ben", { headers: { Cookie: user } })).status, 401);
  console.log("clients,success,failed,p50_ms,p95_ms,p99_ms");
  for (const clients of [1, 5, 10, 25, 50]) {
    const result = await Promise.allSettled(Array.from({ length: clients }, async () => {
      const t = performance.now();
      const response = await request("/api/durum", { headers: { Connection: "close" }, signal: AbortSignal.timeout(5000) });
      assert.equal(response.status, 200);
      await response.json();
      return performance.now() - t;
    }));
    const latency = result.filter(x => x.status === "fulfilled").map(x => x.value).sort((a, b) => a - b);
    const p = percentile => latency[Math.ceil(latency.length * percentile / 100) - 1]?.toFixed(1) ?? "N/A";
    console.log([clients, latency.length, clients - latency.length, p(50), p(95), p(99)].join(","));
    assert.ok(latency.length > 0);
  }
  if (modelProbe) {
    for (const run of ["model_cold", "model_warm"]) {
      const begin = performance.now();
      const response = await request("/api/sor", body("POST", {
        soru: "Belgedeki protokolün adını tek kelimeyle yaz.",
        ekler: [{ ad: "protokol.txt", metin: "Protokolün adı TCP." }],
      }, admin));
      assert.equal(response.status, 200);
      const text = new TextDecoder();
      let pending = "";
      let terminal;
      let output = "";
      let first;
      let pieces = 0;
      for await (const bytes of response.body) {
        pending += text.decode(bytes, { stream: true });
        const lines = pending.split("\n");
        pending = lines.pop();
        for (const line of lines) {
          if (!line.startsWith("data: ")) continue;
          const event = JSON.parse(line.slice(6));
          if (event.tip === "parca") {
            first ??= performance.now() - begin;
            output += event.metin;
            pieces += 1;
          }
          if (event.tip === "hata" || event.tip === "bitti") terminal = event;
        }
      }
      assert.equal(terminal?.tip, "bitti", JSON.stringify(terminal));
      assert.ok(output.includes("TCP"), output);
      console.log(JSON.stringify({ run, first_piece_ms: Math.round(first),
        end_to_end_ms: Math.round(performance.now() - begin), stream_pieces: pieces }));
    }
  }
} catch (error) {
  console.error(stderr);
  throw error;
} finally {
  if (child && child.exitCode === null) {
    const closed = new Promise(resolve => child.once("close", resolve));
    child.kill();
    await closed;
  }
  await rm(root, { recursive: true, force: true });
}
