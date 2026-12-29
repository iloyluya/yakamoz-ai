/* Ders çalışma alanı; ders seçimi, notlar ve yönetici işlemleri. */
let dersKodu = "";
let dersler = [];
let dersBelgeleri = [];
let dersSekme = "notlar";
let dersDegisiyor = false;
let dersYukleniyor = false;
let dersPanelMesaji = "";
let dersPanelHatasi = false;
let dersYenileSuruyor = false;

const seciliDers = () => dersler.find(ders => ders.kod === dersKodu);
const dersYolu = (yol, kod = dersKodu) => kod ? yol + "?ders=" + encodeURIComponent(kod) : yol;
const dersRolleri = { yonetici: "Yönetici", ogretmen: "Öğretmen", ogrenci: "Öğrenci" };
const dersDurumlari = {
  bos: "Bu derse henüz not eklenmedi.",
  sirada: "Notlar indeksleme sırasında.",
  isleniyor: "Notlar indeksleniyor…",
  hazir: "Ders notları aramaya hazır.",
  hata: "Notlar indekslenemedi. Belgeyi yeniden yükleyin.",
};

async function dersIstegi(yol, secenek) {
  const yanit = await fetch(yol, secenek);
  const veri = await yanit.json();
  if (!yanit.ok) throw new Error(veri.hata || yanit.statusText);
  return veri;
}

function dersJson(method, data) {
  return { method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(data) };
}

function dersListesiniCiz() {
  $("dersler-kutu").hidden = !kimlik;
  $("ders-ekle-ac").hidden = !kimlik?.yonetici;
  const liste = $("ders-listesi");
  liste.replaceChildren();
  const secenekler = [{ kod: "", ad: "Genel sohbet" }, ...dersler];
  for (const ders of secenekler) {
    const dugme = document.createElement("button");
    dugme.type = "button";
    dugme.className = "ders-sec";
    dugme.dataset.ders = ders.kod;
    dugme.setAttribute("aria-pressed", String(ders.kod === dersKodu));
    const ad = document.createElement("span");
    ad.textContent = ders.ad;
    dugme.append(ad);
    if (ders.kod) {
      const kod = document.createElement("small");
      kod.className = "ders-kucuk";
      kod.textContent = ders.kod.toUpperCase() + " · " + dersRolleri[ders.rol];
      dugme.append(kod);
    }
    liste.append(dugme);
  }
  $("ders-listesi-durum").textContent = !dersler.length && !kimlik?.yonetici
    ? "Üye olduğun dersler burada görünür."
    : "";
}

function dersPaneliniCiz() {
  const ders = seciliDers();
  $("ders-panel").hidden = !ders;
  $("ders-baslik").hidden = !ders;
  $("ekle").hidden = !!ders;
  document.body.classList.toggle("ders-acik", !!ders);
  if (!ders) return;
  $("secili-ders-ad").textContent = ders.ad;
  $("secili-ders-kod").textContent = ders.kod.toUpperCase() + " · " + dersRolleri[ders.rol];
  $("ders-yukle-ac").hidden = !ders.yukleyebilir;
  $("ders-yukle-ac").disabled = dersYukleniyor;
  $("ders-uyeler-ac").hidden = !kimlik?.yonetici;
  $("ders-sil").hidden = !kimlik?.yonetici;
  $("ders-tum-notlar").setAttribute("aria-pressed", String(dersSekme === "notlar"));
  $("ders-kaynak").setAttribute("aria-pressed", String(dersSekme === "kaynak"));
  const durum = $("ders-panel-durum");
  durum.textContent = dersPanelMesaji || dersDurumlari[ders.durum] || "";
  durum.classList.toggle("ders-hata", dersPanelMesaji ? dersPanelHatasi : ders.durum === "hata");
  const icerik = $("ders-panel-icerik");
  if (dersSekme === "kaynak") {
    const son = aktif()?.mesajlar.findLast(mesaj => mesaj.rol === "asistan");
    icerik.innerHTML = son?.kaynaklar?.length ? son.kaynaklar.map(kaynak => {
      const url = kaynak.belge ? dersBelgeBaglantisi(kaynak.belge, kaynak.sayfa) : "";
      const baslik = url
        ? '<a href="' + kacis(url) + '" target="_blank" rel="noopener">' + kacis(kaynak.etiket) + '</a>'
        : '<strong>' + kacis(kaynak.etiket) + '</strong>';
      return '<div class="ders-belge">' + baslik +
        (kaynak.pasaj ? '<blockquote class="ders-pasaj">' + kacis(kaynak.pasaj) + '</blockquote>' : "") + '</div>';
    }).join("") : '<p class="ders-kucuk">Son cevabın kaynakları burada görünür.</p>';
  } else {
    icerik.innerHTML = dersBelgeleri.length ? dersBelgeleri.map(belge =>
      '<div class="ders-belge ders-belge-satir"><div><a href="' + kacis(dersBelgeBaglantisi(belge.ad)) +
      '" target="_blank" rel="noopener">' + kacis(belge.ad) + '</a><small class="ders-kucuk">' +
      kacis(boyutYaz(belge.boyut_kb * 1024)) + '</small></div>' +
      (ders.yukleyebilir ? '<button type="button" class="ders-mini tehlike" data-belge-sil="' + kacis(belge.ad) + '">Sil</button>' : "") +
      '</div>'
    ).join("") : '<p class="ders-kucuk">Henüz belge yok.</p>';
  }
}

function dersBelgeBaglantisi(ad, sayfa) {
  const fragment = sayfa && /\.pdf$/i.test(ad) ? "#page=" + encodeURIComponent(sayfa) : "";
  return dersYolu("/api/belge") + "&ad=" + encodeURIComponent(ad) + fragment;
}

function dersPaneliniAc(acik) {
  document.body.classList.toggle("ders-panel-acik", acik);
  $("ders-notlar-ac").setAttribute("aria-expanded", String(acik));
  if (acik) menuKapat();
}

async function dersleriYenile() {
  if (!kimlik || dersYenileSuruyor) return;
  const hesap = kimlik.id;
  dersYenileSuruyor = true;
  try {
    const yeni = await dersIstegi("/api/dersler");
    if (kimlik?.id !== hesap) return;
    const degisti = JSON.stringify(yeni) !== JSON.stringify(dersler);
    dersler = yeni;
    if (dersKodu && !seciliDers()) {
      if (iptal) iptal.abort();
      if (!iptal) await dersSec("");
    }
    if (degisti) dersListesiniCiz();
    const kod = dersKodu;
    if (seciliDers()) {
      const belgeler = await dersIstegi(dersYolu("/api/belgeler", kod));
      if (kimlik?.id === hesap && kod === dersKodu &&
          (degisti || JSON.stringify(belgeler) !== JSON.stringify(dersBelgeleri))) {
        dersBelgeleri = belgeler;
        dersPaneliniCiz();
      }
    }
  } finally {
    dersYenileSuruyor = false;
  }
}

async function dersSec(kod) {
  if (!kimlik || dersDegisiyor || kod === dersKodu) return;
  if (iptal) {
    $("ders-listesi-durum").textContent = "Dersi değiştirmek için mevcut cevabı bitir veya durdur.";
    return;
  }
  dersDegisiyor = true;
  const hesap = kimlik.id;
  dugmeDurumu();
  try {
    clearTimeout(kayitZamanlayici);
    await sunucuyaYaz();
    const yeniSohbetler = await dersIstegi(dersYolu("/api/sohbetler", kod));
    if (kimlik?.id !== hesap) return;
    dersKodu = kod;
    sohbetler = yeniSohbetler;
    aktifId = [...sohbetler].sort((a, b) => b.guncel - a.guncel)[0]?.id ?? null;
    bekleyenEkler = [];
    soruKutusu.value = "";
    boyutla();
    ekleriCiz();
    dersBelgeleri = [];
    dersSekme = "notlar";
    dersPanelMesaji = "";
    dersPaneliniAc(false);
    dersListesiniCiz();
    soruKutusu.placeholder = kod ? "Bu dersin notlarına bir soru sor…" : "Mesaj yaz, dosya ya da resim ekle…";
    hepsiniCiz();
    gecmisiCiz();
    menuKapat();
    await dersleriYenile();
  } catch (e) {
    $("ders-listesi-durum").textContent = e.message;
  } finally {
    dersDegisiyor = false;
    dugmeDurumu();
  }
}

function dersOturumunuSifirla() {
  dersKodu = "";
  dersler = [];
  dersBelgeleri = [];
  dersSekme = "notlar";
  dersPanelMesaji = "";
  dersPaneliniAc(false);
  $("ders-olustur-dialog").close();
  $("ders-uyeler-dialog").close();
  soruKutusu.placeholder = "Mesaj yaz, dosya ya da resim ekle…";
  dersListesiniCiz();
  dersPaneliniCiz();
}

function dersKaynakCiz(goster = false) {
  if (!dersKodu) return;
  if (goster) dersSekme = "kaynak";
  dersPaneliniCiz();
}

async function dersUyeleriYenile(kod) {
  const liste = await dersIstegi(dersYolu("/api/ders/uyeler", kod));
  if (kod === dersKodu) dersUyeleriniCiz(liste);
}

function dersUyeleriniCiz(liste) {
  $("ders-uye-liste").innerHTML = liste.length ? liste.map(uye =>
    '<div class="ders-uye"><span><strong>' + kacis(uye.gorunen_ad) + '</strong><br><small class="ders-kucuk">@' +
    kacis(uye.kullanici_adi) + " · " + kacis(dersRolleri[uye.rol]) + '</small></span><button type="button" class="ders-mini" data-uye-kaldir="' +
    kacis(uye.kullanici_adi) + '">Erişimi kaldır</button></div>'
  ).join("") : '<p class="ders-kucuk">Henüz öğretmen veya öğrenci eklenmedi.</p>';
}

function dersFormDurumu(form, metin, hata = false) {
  const durum = form.parentElement.querySelector(".ders-dialog-durum");
  durum.textContent = metin;
  durum.classList.toggle("ders-hata", hata);
}

function dersArayuzunuBaslat() {
  $("ders-listesi").addEventListener("click", e => {
    const dugme = e.target.closest("[data-ders]");
    if (dugme) dersSec(dugme.dataset.ders);
  });
  $("ders-notlar-ac").addEventListener("click", () => dersPaneliniAc(true));
  $("ders-panel-kapat").addEventListener("click", () => {
    dersPaneliniAc(false);
    $("ders-notlar-ac").focus();
  });
  $("ders-tum-notlar").addEventListener("click", () => { dersSekme = "notlar"; dersPaneliniCiz(); });
  $("ders-kaynak").addEventListener("click", () => { dersSekme = "kaynak"; dersPaneliniCiz(); });
  document.querySelectorAll("[data-dialog-kapat]").forEach(dugme => {
    dugme.addEventListener("click", () => dugme.closest("dialog").close());
  });

  $("ders-ekle-ac").addEventListener("click", () => {
    const form = $("ders-olustur-form");
    form.reset();
    dersFormDurumu(form, "");
    menuKapat();
    $("ders-olustur-dialog").showModal();
  });
  $("ders-olustur-form").addEventListener("submit", async e => {
    e.preventDefault();
    const form = e.currentTarget, button = form.querySelector("button[type=submit]");
    button.disabled = true;
    try {
      const ders = await dersIstegi("/api/dersler", dersJson("POST", Object.fromEntries(new FormData(form))));
      $("ders-olustur-dialog").close();
      await dersleriYenile();
      await dersSec(ders.kod);
    } catch (e) { dersFormDurumu(form, e.message, true); }
    finally { button.disabled = false; }
  });

  $("ders-uyeler-ac").addEventListener("click", async () => {
    const form = $("ders-uyeler-form");
    form.reset();
    dersFormDurumu(form, "");
    $("ders-uye-liste").replaceChildren();
    $("ders-uyeler-baslik").textContent = (seciliDers()?.ad || "") + " üyeleri";
    $("ders-uyeler-dialog").showModal();
    try { await dersUyeleriYenile(dersKodu); }
    catch (e) { dersFormDurumu(form, e.message, true); }
  });
  $("ders-uyeler-form").addEventListener("submit", async e => {
    e.preventDefault();
    const form = e.currentTarget, button = form.querySelector("button[type=submit]");
    button.disabled = true;
    try {
      dersUyeleriniCiz(await dersIstegi(dersYolu("/api/ders/uyeler"), dersJson("PUT", Object.fromEntries(new FormData(form)))));
      form.reset();
      dersFormDurumu(form, "Üyelik kaydedildi.");
    } catch (e) { dersFormDurumu(form, e.message, true); }
    finally { button.disabled = false; }
  });
  $("ders-uye-liste").addEventListener("click", async e => {
    const button = e.target.closest("[data-uye-kaldir]");
    if (!button) return;
    button.disabled = true;
    const form = $("ders-uyeler-form");
    try {
      dersUyeleriniCiz(await dersIstegi(dersYolu("/api/ders/uyeler"), dersJson("PUT", {
        kullanici_adi: button.dataset.uyeKaldir, rol: null,
      })));
      dersFormDurumu(form, "Ders erişimi kaldırıldı.");
    } catch (e) { dersFormDurumu(form, e.message, true); }
    finally { button.disabled = false; }
  });

  $("ders-panel-icerik").addEventListener("click", async e => {
    const button = e.target.closest("[data-belge-sil]");
    const ders = seciliDers();
    if (!button || !ders?.yukleyebilir) return;
    const ad = button.dataset.belgeSil;
    if (!window.confirm("“" + ad + "” bu dersten silinsin mi? Bu işlem geri alınamaz.")) return;
    button.disabled = true;
    try {
      await dersIstegi(dersYolu("/api/belge/sil", ders.kod) + "&ad=" + encodeURIComponent(ad), { method: "POST" });
      dersPanelMesaji = ad + " silindi. Notlar yeniden hazırlanıyor.";
      dersPanelHatasi = false;
      await dersleriYenile();
    } catch (err) {
      dersPanelMesaji = err.message;
      dersPanelHatasi = true;
    } finally {
      dersPaneliniCiz();
    }
  });

  $("ders-sil").addEventListener("click", async () => {
    const ders = seciliDers();
    if (!ders || !kimlik?.yonetici) return;
    if (!window.confirm("“" + ders.ad + "” dersi; notları, indeksi ve bu dersteki bütün sohbetlerle birlikte silinsin mi? Bu işlem geri alınamaz.")) return;
    const button = $("ders-sil");
    button.disabled = true;
    try {
      await dersIstegi(dersYolu("/api/ders/sil", ders.kod), { method: "POST" });
      await dersleriYenile();
    } catch (err) {
      dersPanelMesaji = err.message;
      dersPanelHatasi = true;
      dersPaneliniCiz();
    } finally {
      button.disabled = false;
    }
  });

  const girdi = $("ders-dosyalar");
  $("ders-yukle-ac").addEventListener("click", () => girdi.click());
  girdi.addEventListener("change", async () => {
    const ders = seciliDers(), files = [...girdi.files];
    girdi.value = "";
    if (!ders?.yukleyebilir || !files.length || dersYukleniyor) return;
    dersYukleniyor = true;
    const hatalar = [];
    let yuklenen = 0;
    try {
      for (const file of files) {
        if (ders.kod !== dersKodu || !kimlik) break;
        const ayni = dersBelgeleri.some(b => b.ad.toLocaleLowerCase("tr") === file.name.toLocaleLowerCase("tr"));
        if (ayni && !window.confirm("“" + file.name + "” bu derste var. Dosyanın yeni sürümüyle değiştirilsin mi?")) continue;
        dersPanelMesaji = file.name + " yükleniyor…";
        dersPanelHatasi = false;
        dersPaneliniCiz();
        try {
          const hedef = dersYolu("/api/yukle", ders.kod) + "&ad=" + encodeURIComponent(file.name) + (ayni ? "&degistir=1" : "");
          await dersIstegi(hedef, { method: "POST", body: file });
          yuklenen++;
        } catch (e) { hatalar.push(file.name + ": " + e.message); }
      }
      if (ders.kod === dersKodu) {
        dersSekme = "notlar";
        dersPanelMesaji = hatalar.length ? hatalar.join(" · ") :
          yuklenen ? yuklenen + " belge yüklendi. Arama için hazırlanıyor." : "";
        dersPanelHatasi = !!hatalar.length;
        await dersleriYenile();
      }
    } catch (e) {
      dersPanelMesaji = e.message;
      dersPanelHatasi = true;
    } finally {
      dersYukleniyor = false;
      dersPaneliniCiz();
    }
  });

  setInterval(() => {
    if (!kimlik) return;
    if (seciliDers()?.durum === "hazir" && !dersPanelHatasi && !dersYukleniyor) dersPanelMesaji = "";
    dersleriYenile().then(() => {
      if (!dersPanelMesaji && dersKodu) $("ders-panel-durum").textContent = dersDurumlari[seciliDers()?.durum] || "";
    }).catch(() => {});
  }, 4000);
}

