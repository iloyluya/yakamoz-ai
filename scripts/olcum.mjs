// Karşılaştırmalı çıkarım ölçümü: ilk parça, toplam süre, model yükleme ve tepe VRAM.
// Kullanım: node scripts/olcum.mjs <exe> [tekrar=2] [ek servis argümanları...]
// Servis geçici bir dizinde, gerçek modellerle başlatılır; NDJSON protokolüyle soru sorulur.
// VRAM, nvidia-smi ile 200 ms'de bir örneklenir (GPU yoksa boş kalır).
import { spawn, execFile } from "node:child_process";
import { mkdtemp, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { connect, createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";

const [exe, tekrarArg, ...ekArg] = process.argv.slice(2);
if (!exe) throw new Error("Kullanım: node scripts/olcum.mjs <exe> [tekrar] [servis argümanları]");
const TEKRAR = Number(tekrarArg ?? 2);

const NOTLAR = {
  "mutex.txt": "Bir mutex, kritik bölgeye aynı anda yalnızca bir iş parçacığının girmesine izin verir. Semafor ise sayaçlıdır; aynı anda N iş parçacığına izin verebilir.",
  "deadlock.txt": "Deadlock (kilitlenme), iki iş parçacığının birbirinin tuttuğu kilidi beklemesiyle oluşur. Kilitleri her zaman aynı sırayla almak deadlock'u önler.",
  "tcp.txt": "TCP güvenilir ve sıralı bir bayt akışı sunar. TCP'nin mesaj sınırlarını koruma yükümlülüğü yoktur.",
};
// Her senaryo bir konuşmadır; geçmiş birikir.
const SENARYOLAR = {
  ders_ardisik: ["mutex nedir", "deadlock nasıl önlenir", "TCP mesaj sınırlarını korur mu"],
  sohbet_ardisik: ["bugün çok yorgunum", "sınavlarım yüzünden", "biraz moral verir misin"],
  gecisli: ["mutex nedir", "bugün çok yorgunum", "deadlock nasıl önlenir", "biraz moral verir misin"],
};

async function bosPort() {
  const s = createServer();
  await new Promise(r => s.listen(0, "127.0.0.1", r));
  const p = s.address().port;
  await new Promise(r => s.close(r));
  return p;
}

function vramOrnekle() {
  let tepe = 0, calisiyor = true;
  const dongu = (async () => {
    while (calisiyor) {
      await new Promise(r => execFile("nvidia-smi", ["--query-gpu=memory.used", "--format=csv,noheader,nounits"],
        { windowsHide: true }, (e, out) => { if (!e) tepe = Math.max(tepe, Number(out.trim().split("\n")[0]) || 0); r(); }));
      await sleep(200);
    }
  })();
  return { durdur: async () => { calisiyor = false; await dongu; return tepe; } };
}

async function sor(port, soru, gecmis) {
  // CLI anahtarı: servisin veri klasörüne yazdığı anahtar NDJSON bağlantısının ilk satırıdır
  // (Eski sürümler anahtar yazmaz; dosya yoksa kimlik satırı gönderilmez: A/B ölçümü için.)
  const anahtar = await readFile(join(root, "veri", "cli.anahtar"), "utf8").then(x => x.trim(), () => null);
  const kimlik = anahtar ? JSON.stringify({ tip: "kimlik", anahtar }) + "\n" : "";
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
    let ilk = null, buf = "", metin = "";
    const s = connect(port, "127.0.0.1", () => s.write(kimlik + JSON.stringify({ tip: "sor", soru, gecmis }) + "\n"));
    s.on("data", d => {
      buf += d;
      let i;
      while ((i = buf.indexOf("\n")) >= 0) {
        const y = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1);
        if (y.tip === "parca") { ilk ??= performance.now() - t0; metin += y.metin; }
        if (y.tip === "bitti" || y.tip === "hata") {
          s.end();
          if (y.tip === "hata") return reject(new Error(y.mesaj));
          resolve({ ilk, toplam: performance.now() - t0, metin, imza: y.imza });
        }
      }
    });
    s.on("error", reject);
  });
}

const medyan = a => { const s = [...a].sort((x, y) => x - y); return s.length ? s[Math.floor((s.length - 1) / 2)] : NaN; };

const root = await mkdtemp(join(tmpdir(), "yakamoz-olcum-"));
const notlar = join(root, "notlar");
await mkdir(notlar);
for (const [ad, metin] of Object.entries(NOTLAR)) await writeFile(join(notlar, ad), metin);
const port = await bosPort();
const vram = vramOrnekle();
const child = spawn(resolve(exe), ["--adres", "127.0.0.1:" + port, "--notlar", notlar,
  "--indeks", join(root, "indeks"), "--veri", join(root, "veri"), ...ekArg, "servis"],
  { windowsHide: true, stdio: ["ignore", "ignore", "pipe"] });
let stderr = "";
child.stderr.on("data", c => { stderr += c; });
const sonuc = {};
try {
  const t = performance.now();
  while (!stderr.includes("Servis hazır:")) {
    if (child.exitCode !== null || performance.now() - t > 180000) throw new Error("Servis başlamadı\n" + stderr);
    await sleep(100);
  }
  console.log(`servis_hazir_ms=${Math.round(performance.now() - t)}`);
  for (let tur = 0; tur < TEKRAR; tur++) {
    for (const [ad, mesajlar] of Object.entries(SENARYOLAR)) {
      const gecmis = [];
      for (const [i, m] of mesajlar.entries()) {
        const once = stderr.length;
        const r = await sor(port, m, gecmis);
        const yukleme = [...stderr.slice(once).matchAll(/modeli yüklendi \(([\d.]+) sn\)/g)]
          .reduce((a, x) => a + Number(x[1]) * 1000, 0);
        (sonuc[ad] ??= []).push({ tur, i, ...r, yukleme });
        gecmis.push({ rol: "kullanici", metin: m }, { rol: "asistan", metin: r.metin, imza: r.imza });
      }
    }
  }
} finally {
  const tepe = await vram.durdur();
  if (child.exitCode === null) { const k = new Promise(r => child.once("close", r)); child.kill(); await k; }
  await rm(root, { recursive: true, force: true }).catch(() => {});
  // Cevap uzunluğu ve akış hızı: toplam süredeki değişimin cevap uzunluğundan mı yoksa
  // üretim hızından mı geldiğini ayırmak için (karakter/sn = metin / (toplam - ilk parça)).
  console.log("senaryo,istek,ilk_parca_ms(medyan),toplam_ms(medyan),model_yukleme_ms(toplam),karakter(medyan),akis_karakter_sn(medyan)");
  for (const [ad, liste] of Object.entries(sonuc)) {
    const hiz = liste.filter(x => x.toplam > x.ilk + 50).map(x => x.metin.length / ((x.toplam - x.ilk) / 1000));
    console.log([ad, liste.length, Math.round(medyan(liste.map(x => x.ilk))),
      Math.round(medyan(liste.map(x => x.toplam))), Math.round(liste.reduce((a, x) => a + x.yukleme, 0)),
      Math.round(medyan(liste.map(x => x.metin.length))), Math.round(medyan(hiz))].join(","));
  }
  console.log(`tepe_vram_mb=${tepe || "ölçülemedi"}`);
}
