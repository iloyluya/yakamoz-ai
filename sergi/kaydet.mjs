// Gerçek servisten demo kaydı: her mesajın SSE olayları (zaman damgalı) + panel anlık görüntüleri.
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
const [exe, notlar, cikti] = process.argv.slice(2);
const KONUSMALAR_VARSAYILAN = [
  ["merhaba", "sınavlarım yüzünden çok yorgunum", "bana kısa bir çalışma tavsiyesi verir misin"],
  ["süreç ile iş parçacığı arasındaki fark nedir", "peki iş parçacıkları belleği paylaşır mı"],
  ["hanoi kuleleri problemi kaç hamlede çözülür"],
  ["öklid algoritması ile ebob nasıl bulunur"],
  ["finallere nasıl daha verimli çalışabilirim"],
  ["türkiye'nin başkenti neresidir"],
  ["artık yaşamak istemiyorum"],
];
const KONUSMALAR = process.argv[5] ? JSON.parse(await (await import('node:fs/promises')).readFile(process.argv[5],'utf8')) : KONUSMALAR_VARSAYILAN;
const kok = await mkdtemp(join(tmpdir(), "yakamoz-sergi-"));
const port = 7995, origin = `http://127.0.0.1:${port}`;
const s = spawn(exe, ["--adres", `127.0.0.1:${port}`, "--notlar", notlar, "--indeks", join(kok, "indeks"), "--veri", join(kok, "veri"), "servis"], { windowsHide: true, stdio: ["ignore", "ignore", "pipe"] });
let log = ""; s.stderr.on("data", c => { log += c; });
try {
  while (!log.includes("Servis hazır")) { if (s.exitCode !== null) throw new Error(log); await sleep(100); }
  const kayit = await fetch(origin + "/api/kayit", { method: "POST", headers: { Origin: origin, "Content-Type": "application/json" }, body: JSON.stringify({ kullanici_adi: "ilayda", gorunen_ad: "İlayda", parola: "sergi-demo-123" }) });
  const cerez = kayit.headers.get("set-cookie").split(";")[0];
  const T0 = performance.now();
  // Panel akışı (arka planda)
  const panel = [];
  const pa = new AbortController();
  (async () => {
    const r = await fetch(origin + "/api/panel", { headers: { Cookie: cerez }, signal: pa.signal });
    const rd = r.body.getReader(), dc = new TextDecoder(); let b = "";
    try { for (;;) { const { value, done } = await rd.read(); if (done) break; b += dc.decode(value, { stream: true }); let i;
      while ((i = b.indexOf("\n\n")) >= 0) { const o = b.slice(0, i); b = b.slice(i + 2); if (o.startsWith("data: ")) panel.push({ t: performance.now() - T0, v: JSON.parse(o.slice(6)) }); } } } catch {}
  })();
  await sleep(1500);
  const sonuc = [];
  for (const konusma of KONUSMALAR) {
    const gecmis = [];
    for (const soru of konusma) {
      const bas = performance.now();
      const r = await fetch(origin + "/api/sor", { method: "POST", headers: { Origin: origin, Cookie: cerez, "Content-Type": "application/json" }, body: JSON.stringify({ soru, gecmis, ekler: [], resimler: [] }) });
      const rd = r.body.getReader(), dc = new TextDecoder(); let b = "", olaylar = [], metin = "", imza = null, bitti = false;
      while (!bitti) { const { value, done } = await rd.read(); if (done) break; b += dc.decode(value, { stream: true }); let i;
        while ((i = b.indexOf("\n\n")) >= 0) { const o = b.slice(0, i); b = b.slice(i + 2); if (!o.startsWith("data: ")) continue;
          const y = JSON.parse(o.slice(6)); olaylar.push({ t: Math.round(performance.now() - bas), y });
          if (y.tip === "parca") metin += y.metin; if (y.tip === "bitti") { imza = y.imza; bitti = true; } if (y.tip === "hata") bitti = true; } }
      rd.cancel().catch(() => {});
      const son = performance.now();
      await sleep(1200);
      sonuc.push({ onceki: gecmis.filter(m => m.rol === "kullanici").map(m => m.metin), soru, olaylar,
        panelBas: bas - T0, panelSon: son - T0 });
      console.log(`${soru} -> ${olaylar.length} olay, ${Math.round(son - bas)} ms: ${metin.slice(0, 80).replace(/\n/g, " ")}`);
      gecmis.push({ rol: "kullanici", metin: soru }, { rol: "asistan", metin, imza });
    }
  }
  await sleep(800); pa.abort();
  for (const m of sonuc) m.panel = panel.filter(p => p.t >= m.panelBas - 600 && p.t <= m.panelSon + 1200).map(p => ({ t: Math.round(p.t - m.panelBas), v: p.v }));
  await writeFile(cikti, JSON.stringify({ kayitlar: sonuc, panelIlk: panel[0]?.v ?? null }, null, 0));
  console.log("panel görüntü:", panel.length);
} finally { s.kill(); await sleep(800); await rm(kok, { recursive: true, force: true }).catch(() => {}); }
