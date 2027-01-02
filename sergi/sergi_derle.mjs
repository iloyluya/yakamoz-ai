// Dijital sergi için tek dosyalık, sunucusuz Yakamoz AI demosu üretir.
//
//   node sergi/sergi_derle.mjs [çıktı.html]
//
// Gerçek arayüzü (web/index.html + web/ders.js) olduğu gibi kullanır; /api/* çağrılarını
// tarayıcı içinde karşılayan küçük bir taklit katman ekler. Cevaplar model çalıştırılarak
// üretilmez: gerçek servisten (RTX 3050) kaydedilmiş SSE olayları, kaydedildikleri zamanlamayla
// yeniden oynatılır (kayıt: sergi/kaydet.mjs -> sergi/kayit.json).
import { readFileSync, writeFileSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const kok = join(dirname(fileURLToPath(import.meta.url)), "..");
const oku = (y) => readFileSync(join(kok, y), "utf8");
const cikti = process.argv[2] ?? join(kok, "sergi", "yakamoz-sergi.html");

let html = oku("web/index.html");
const dersJs = oku("web/ders.js");
const kayit = JSON.parse(oku("sergi/kayit.json"));
const qr = oku("sergi/github-qr.svg");
const rag = oku("src/rag.rs");

// Kriz ifadeleri Rust kaynağından alınır: demo, servisle aynı deterministik kuralı uygular.
const kriz = [...rag.match(/const KRIZ_IFADELERI: &\[&str\] = &\[([\s\S]*?)\];/)[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
if (kriz.length < 20) throw new Error("KRIZ_IFADELERI okunamadı");

function degistir(eski, yeni) {
  const n = html.split(eski).length - 1;
  if (n !== 1) throw new Error(`Beklenen metin ${n} kez bulundu: ${eski.slice(0, 60)}`);
  html = html.replace(eski, () => yeni);
}

// 1) ders.js satır içine
degistir('<script src="/ders.js"></script>', `<script>\n${dersJs}\n</script>`);

// 2) Karşılama ekranı: kayıtlı sorulardan öneri grupları
degistir(
  "  html += `<div class=\"grup\"><h3>💬 Sohbet</h3>` +\n" +
  "    sohbet.map(([g, m]) => `<button class=\"oneri\" type=\"button\" data-soru=\"${kacis(m)}\">${kacis(g)}</button>`).join(\"\") +\n" +
  "    `<button class=\"oneri\" type=\"button\" data-ekle=\"1\">Bir dosya ya da resim gönder</button></div>`;",
  "  html += SERGI_ONERILERI.map(([baslik, liste]) => `<div class=\"grup\"><h3>${baslik}</h3>` +\n" +
  "    liste.map(([g, m]) => `<button class=\"oneri\" type=\"button\" data-soru=\"${kacis(m)}\">${kacis(g)}</button>`).join(\"\") + `</div>`).join(\"\");",
);

// 3) Taklit sunucu: uygulama betiklerinden önce çalışmalı
const taklit = `<script>
"use strict";
const SERGI_ONERILERI = [
  ["💬 Sohbet", [["Merhaba", "merhaba"], ["Sınavlar yüzünden yorgunum", "sınavlarım yüzünden çok yorgunum"], ["Finallere nasıl çalışmalıyım?", "Finallere nasıl daha verimli çalışabilirim?"]]],
  ["📚 Ders notlarından", [["Süreç ile iş parçacığı farkı", "Süreç ile iş parçacığı arasındaki fark nedir?"], ["Algoritma nedir?", "Algoritma nedir?"], ["Seçmeli sıralama nasıl çalışır?", "Seçmeli sıralama nasıl çalışır?"]]],
  ["🛟 Güvenlik", [["Kriz mesajı örneği", "Artık yaşamak istemiyorum"]]],
];
(() => {
  const KAYIT = ${JSON.stringify(kayit)};
  const KRIZ = ${JSON.stringify(kriz)};
  const GITHUB = "https://github.com/iloyluya/yakamoz-ai";
  const KIMLIK = { id: "sergi", kullanici_adi: "ilayda", gorunen_ad: "İlayda", kisilik: "", yonetici: true };
  const acilis = performance.now();

  const sade = (s) => s.toLocaleLowerCase("tr").replace(/ı/g, "i").replace(/ş/g, "s").replace(/ğ/g, "g")
    .replace(/ü/g, "u").replace(/ö/g, "o").replace(/ç/g, "c");
  const kokler = (s) => new Set(sade(s).replace(/[^a-z0-9]+/g, " ").trim().split(" ").filter(Boolean).map((k) => k.slice(0, 5)));
  const benzerlik = (a, b) => { let o = 0; for (const k of a) if (b.has(k)) o++; return o / (a.size + b.size - o || 1); };

  function kayitBul(soru, oncekiler) {
    const s = kokler(soru), on = oncekiler.map(sade).join("|");
    let enIyi = null, puan = 0;
    for (const r of KAYIT.kayitlar) {
      const p = benzerlik(s, kokler(r.soru)) + (r.onceki.map(sade).join("|") === on ? 0.01 : 0);
      if (p > puan) { puan = p; enIyi = r; }
    }
    return puan >= 0.5 ? enIyi : null;
  }
  const krizKaydi = KAYIT.kayitlar.find((r) => KRIZ.some((i) => sade(r.soru).includes(i)));

  function hazirCevap(metin) {
    const olaylar = [], parcalar = metin.match(/\\S+\\s*/g);
    parcalar.forEach((p, i) => olaylar.push({ t: 300 + i * 45, y: { tip: "parca", metin: p } }));
    olaylar.push({ t: 300 + parcalar.length * 45, y: { tip: "bitti", sure_ms: 300 + parcalar.length * 45 } });
    return { olaylar, panel: [] };
  }
  const listele = () => KAYIT.kayitlar.map((r) => "- " + r.soru.replace(/^./, (c) => c.toLocaleUpperCase("tr"))).join("\\n");
  const KAYITSIZ = () => hazirCevap("Bu sayfa Yakamoz AI'ın sergi kopyası: burada model çalışmıyor, cevaplar gerçek sistemden " +
    "önceden kaydedildi. Bu soru kayıtlarda yok. Kayıtlı sorulardan birini deneyebilirsin:\\n\\n" + listele() +
    "\\n\\nYakamoz'u kendi bilgisayarında tam olarak çalıştırmak için kaynak kod: " + GITHUB);
  const EKSIZ = () => hazirCevap("Sergi kopyasında dosya ve resim inceleme kapalı; bu özellikler yalnızca bilgisayarda " +
    "çalışan sürümde var. Kaynak kod: " + GITHUB);

  // Panel: oynatılan kaydın anlık görüntüleri, boştayken son görüntü
  let oynayan = null, sonGorunum = KAYIT.panelIlk, cevaplanan = 0;
  function panelGorunumu() {
    let v = sonGorunum;
    if (oynayan) {
      const gecen = performance.now() - oynayan.bas;
      for (const p of oynayan.kayit.panel) if (p.t <= gecen) v = p.v;
      sonGorunum = v;
    }
    v = structuredClone(v);
    v.genel.calisma_suresi_sn = KAYIT.panelIlk.genel.calisma_suresi_sn + Math.round((performance.now() - acilis) / 1000);
    v.genel.cevaplanan = cevaplanan;
    v.genel.aktif_baglanti = oynayan ? 2 : 1;
    return v;
  }

  function akis(kayit, sinyal) {
    const kodla = new TextEncoder();
    const zamanlayicilar = [];
    return new ReadableStream({
      start(denetci) {
        const bas = performance.now();
        oynayan = { kayit, bas };
        const bitir = () => { if (oynayan?.bas === bas) oynayan = null; };
        const durdur = () => { zamanlayicilar.forEach(clearTimeout); bitir(); try { denetci.error(new DOMException("Durduruldu", "AbortError")); } catch {} };
        if (sinyal?.aborted) return durdur();
        sinyal?.addEventListener("abort", durdur, { once: true });
        for (const o of kayit.olaylar) {
          zamanlayicilar.push(setTimeout(() => {
            denetci.enqueue(kodla.encode("data: " + JSON.stringify(o.y) + "\\n\\n"));
            if (o.y.tip === "bitti") { cevaplanan++; setTimeout(bitir, 900); setTimeout(() => { try { denetci.close(); } catch {} }, 50); }
          }, o.t));
        }
      },
      cancel() { zamanlayicilar.forEach(clearTimeout); },
    });
  }

  let sohbetler = [];
  const json = (v, durum = 200) => new Response(JSON.stringify(v), { status: durum, headers: { "Content-Type": "application/json" } });
  const kapali = () => json({ hata: "Bu işlem sergi kopyasında kapalı; tam sürüm için: " + GITHUB }, 403);
  const gercekFetch = window.fetch.bind(window);

  window.fetch = async (girdi, ayar = {}) => {
    // Sergi sitesi sayfayı sandbox'lı srcdoc iframe'inde açar (location: about:srcdoc):
    // new URL(yol, location.href) orada hata verir, bu yüzden yol düz metinden ayrılır.
    const ham = typeof girdi === "string" ? girdi : String(girdi?.url ?? girdi);
    if (!ham.startsWith("/api/")) return gercekFetch(girdi, ayar);
    const yol = ham.split(/[?#]/)[0], yontem = (ayar.method || "GET").toUpperCase();
    await new Promise((r) => setTimeout(r, 30));
    switch (yol) {
      case "/api/ben": case "/api/giris": case "/api/kayit": return json(KIMLIK);
      case "/api/cikis": return json({});
      case "/api/durum": return json({ indeksleniyor: false });
      case "/api/dersler": return yontem === "GET" ? json([]) : kapali();
      case "/api/sohbetler":
        if (yontem === "PUT") { sohbetler = JSON.parse(ayar.body); return json({}); }
        return json(structuredClone(sohbetler));
      case "/api/sor": {
        const g = JSON.parse(ayar.body);
        const oncekiler = (g.gecmis || []).filter((m) => m.rol === "kullanici").map((m) => m.metin);
        let k;
        if (KRIZ.some((i) => sade(g.soru).includes(i))) k = krizKaydi;
        else if ((g.ekler || []).length || (g.resimler || []).length) k = EKSIZ();
        else k = kayitBul(g.soru, oncekiler) || KAYITSIZ();
        return new Response(akis(k, ayar.signal), { status: 200, headers: { "Content-Type": "text/event-stream" } });
      }
      default: return kapali();
    }
  };

  const GercekES = window.EventSource;
  window.EventSource = class {
    constructor(adres) {
      if (!String(adres).startsWith("/api/")) return new GercekES(adres);
      this.readyState = 1; this.onmessage = null; this.onerror = null;
      const gonder = () => this.onmessage?.({ data: JSON.stringify(panelGorunumu()) });
      setTimeout(gonder, 50);
      this.zamanlayici = setInterval(gonder, 500);
    }
    close() { clearInterval(this.zamanlayici); this.readyState = 2; }
    addEventListener(tur, f) { if (tur === "message") this.onmessage = f; else if (tur === "error") this.onerror = f; }
  };
})();
</script>`;
degistir("</head>", taklit + "\n</head>");

// 4) Kaynak kod bağlantısı + QR (sade, sağ altta)
const kart = `<style>
#sergi-kart{position:fixed;right:14px;bottom:14px;z-index:40;font:500 12px/1.3 system-ui,sans-serif}
#sergi-kart summary{list-style:none;cursor:pointer;padding:7px 12px;border-radius:999px;background:rgba(11,30,58,.88);color:#e9d9a8;border:1px solid rgba(212,175,95,.45);backdrop-filter:blur(6px)}
#sergi-kart summary::-webkit-details-marker{display:none}
#sergi-kart[open] summary{border-radius:12px 12px 0 0}
#sergi-kart .ic{background:rgba(11,30,58,.95);border:1px solid rgba(212,175,95,.45);border-top:0;border-radius:0 0 12px 12px;padding:12px;width:190px;color:#e8e4d8}
#sergi-kart svg{display:block;width:100%;height:auto;border-radius:6px}
#sergi-kart a{color:#e9d9a8;word-break:break-all}
#sergi-kart p{margin:8px 0 0}
@media (max-width:760px){#sergi-kart{bottom:96px;right:10px}}
</style>
<details id="sergi-kart"><summary>Kayıtlı demo · Kaynak kod</summary><div class="ic">${qr}
<p>Cevaplar gerçek sistemden kaydedildi; burada model çalışmıyor.</p>
<p><a href="https://github.com/iloyluya/yakamoz-ai" target="_blank" rel="noopener">github.com/iloyluya/yakamoz-ai</a></p></div></details>`;
degistir("</body>", kart + "\n</body>");

writeFileSync(cikti, html);
const boyut = statSync(cikti).size;
console.log(`${cikti}: ${(boyut / 1024).toFixed(0)} KB`);
if (boyut > 2 * 1024 * 1024) throw new Error("2 MB sınırı aşıldı");
