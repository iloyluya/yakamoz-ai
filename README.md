# Yakamoz AI

İnternet bağlantısı olmadan, tamamen kendi bilgisayarında çalışan kişisel yapay zekâ ve ders asistanı. Rust ile yazıldı.

Ders sorularını yüklenen notlardan cevaplar ve hangi belgenin hangi sayfasından yararlandığını gösterir. Notlar soruyu cevaplamıyorsa uydurmaz. Ders dışında sohbet arkadaşı gibi konuşur.

## Özellikler

- **Kaynak gösteren ders cevapları:** cevap parça parça akar, sonunda kullanılan not pasajları listelenir.
- **Dersler:** yönetici ders açar, öğretmen ve öğrenci ekler. Her dersin kendi notları, indeksi ve sohbetleri vardır. Öğretmen not yükler ve siler, öğrenci sadece soru sorar.
- **Sohbet:** çoklu sohbet geçmişi, 7 kişilik seçeneği, mesaja PDF/TXT/MD ve resim ekleme, cevabı durdurma.
- **Hesaplar:** Argon2id parola özeti, HttpOnly oturum çerezi. İlk hesap yöneticidir.
- **Güvenlik:** kendine zarar verme ifadelerinde model konuşmaz, sabit destek mesajı gösterilir.
- **Sistem paneli (yönetici):** GPU belleği, yüklü model, token/sn, kuyruk ve her mesajın geçtiği adımlar canlı izlenir.
- **Arayüz:** açık/koyu tema, "O" harfi ay olan logo, WebGL ile ay ışığı vuran hareketli deniz arka planı.

## Mimari

```
 Tarayıcı ──HTTP/SSE──┐
                      ├──> TCP :7878 ──> bağlantı thread'leri ──kuyruk──> ÇIKARIM İŞÇİSİ (tek thread)
 Komut satırı ─NDJSON─┘     (ilk bayta bakarak                          ├─ bge-m3 (gömme)
                             protokol ayırt edilir)                     ├─ dil modeli (GPU, bellekte tek model)
                                                                        └─ vektör depoları (mmap)
 notlar/ klasörü ──(ReadDirectoryChangesW)──> dosya izleyici thread ──"yeniden indeksle"──┘
```

Bir ders sorusunun yolu: (devam sorularında "peki bunu nasıl önlerim" önceki mesajla birleştirilir) → anlamsal + kelime araması (eşik 0,50) → kısa bir model çağrısıyla soruyu doğrudan cevaplayan en fazla iki pasajın seçilmesi → cevabın yalnızca bu pasajlarla üretilip akması → kaynak işaretlerinin kod tarafından eklenmesi.

| Modül | Görevi |
|---|---|
| `belge.rs` | PDF, TXT ve MD dosyalarından sayfa sayfa metin çıkarır, metni örtüşen parçalara böler |
| `gomme.rs` | Metni 1024 boyutlu anlam vektörüne çevirir (bge-m3, llama.cpp ile) |
| `depo.rs` | Kendi ikili biçimimizle vektör deposu. `mmap` ile açılır, SHA-256 ile denetlenir, atomik yazılır |
| `rag.rs` | Arama, kanıt seçimi, istemler, sohbet/bilgi sınıflandırması, kriz algılama, artımlı indeksleme |
| `llm.rs` | Yerel dil modeliyle token token cevap üretir; iptal edilebilir, Çince/Kiril/Arap token'lar yasaklı |
| `hitap.rs` | Cevap filtresi: "siz" hitabını akış sırasında "sen"e çevirir ("yapabilirsiniz" → "yapabilirsin"), istemdeki notları taklit eden parantezli satırları ayıklar; kod bloklarına dokunmaz |
| `servis.rs` | Arka plan servisi: thread'ler, iş kuyruğu, model takası, ders indeksleme, dosya izleme, düzgün kapanma |
| `dersler.rs` | Ders kataloğu, öğretmen/öğrenci rolleri, ders belgeleri ve indeks durumu |
| `hesap.rs` | Hesaplar, oturumlar ve sohbet kayıtları |
| `panel.rs` | Sistem paneli ölçümleri |
| `protokol.rs` | İstemci ile servis arasındaki satır başına bir JSON (NDJSON) protokolü |
| `http.rs` | Elle yazılmış HTTP/1.1 sunucusu, Server-Sent Events, güvenli dosya yükleme |
| `dosya.rs` | Geçici dosya → fsync → rename ile atomik yazma |
| `istemci.rs` | Komut satırı istemcisi |
| `web/` | Web arayüzü (`index.html`, `ders.js`). Dış kaynak kullanmaz, programın içine gömülüdür |

## Kullanılan sistem programlama kavramları

- **Süreçler arası iletişim (IPC):** TCP soketleri, kendi uygulama protokolümüz (NDJSON) ve HTTP/1.1
- **Eşzamanlılık:** her bağlantıya bir thread (thread-per-connection), sınırlı iş kuyruğu (üretici-tüketici), `mpsc` kanalları, kilitsiz atomik sayaçlar
- **Bellek eşlemeli dosyalar:** vektör deposu `mmap` ile açılır, sayfalar ihtiyaç oldukça diskten gelir (demand paging)
- **Dosya sistemi olayları:** klasörü sürekli taramak yerine işletim sistemi bildirimleri (`ReadDirectoryChangesW` / `inotify`), 2 saniyelik debounce
- **Dayanıklı yazma:** önce geçici dosyaya yazılır, `fsync` ile diske aktarılır, sonra `rename` ile atomik olarak yerine konur
- **İptal:** istemci bağlantıyı koparırsa kanal kapanır ve GPU'daki üretim durur
- **Sinyal işleme:** Ctrl+C ile düzgün kapanma (bloklanmış `accept` çağrısı uyandırılır)
- **Güvenlik:** sadece 127.0.0.1, Host/Origin denetimi, boyut sınırları, dizin atlama ve bağlantı (symlink) koruması, rol tabanlı ders erişimi
- **Donanım:** CUDA ile GPU hızlandırma, 4-bit nicemleme ile 7–8B modellerin 6 GB ekran kartı belleğine sığdırılması

## Kurulum ve çalıştırma

Gereksinimler: Rust, Visual Studio C++ Build Tools, CMake. GPU için ayrıca CUDA Toolkit gerekir.

```powershell
.\derle.ps1           # GPU destekli derleme (.\derle.ps1 -Cpu ile sadece CPU)
.\derle.ps1 -Test     # birim testleri
.\baslat.ps1          # servisi başlatır ve tarayıcıda http://127.0.0.1:7878 adresini açar
```

Modeller `../models/` klasöründe durur:

| Model | Görevi |
|---|---|
| `qwen2.5-7b-instruct-q4_k_m.gguf` | Ders soruları, kanıt seçimi, ekli belgeler |
| `turkish-llama-8b-dpo-Q4_K_M.gguf` | Türkçe sohbet |
| `gemma-3-4b-it-Q4_K_M.gguf` + `gemma-3-4b-mmproj-f16.gguf` | Resim anlama |
| `bge-m3-Q8_0.gguf` | Metni vektöre çevirme |

Ortak ders notları `../notlar/` klasörüne konur; servis yeni dosyaları otomatik olarak indeksler. Derslere özel notlar web arayüzünden yüklenir.

Komut satırı kullanımı:

```
ders_asistani servis              # arka plan servisini başlatır
ders_asistani sor "Big-O nedir?"  # servis varsa ona bağlanır, yoksa yerel modda çalışır
ders_asistani durum               # servis istatistiklerini gösterir
ders_asistani ara "hanoi"         # sadece arama yapar (--hibrit, --esik, --json)
ders_asistani indeksle            # notları yeniden indeksler
```

## Ölçümler (RTX 3050 6 GB, i7-13700H)

| Durum | Süre |
|---|---|
| Modellerin yüklenmesi (servis başlangıcında bir kez) | ~7 sn |
| Ders sorusu, ilk parça (kanıt seçimi dahil) | ~3 sn |
| Ders sorusu, cevabın tamamı | ~5–10 sn |
| Sohbet ve ders modeli arasında takas | 5–16 sn |
| 189 sayfalık PDF'in ilk indekslenmesi | ~48 sn |
| Yeni bir not eklenmesi (artımlı indeksleme) | ~1 sn |
| 60 parça içinde vektör araması | <1 ms |

## Not

Windows'ta kullanıcı klasörünün adında Türkçe karakter (İ, ş) olduğunda Visual Studio C++ derleyicisi hata veriyor. Bu yüzden derleme çıktısı `C:\dev\ders-target` klasörüne, Rust kütüphaneleri de `C:\dev\cargo-home` klasörüne yönlendirildi. Ayar [.cargo/config.toml](.cargo/config.toml) dosyasında.

## Teknik belgeler

[Mimari](docs/ARCHITECTURE.md) · [Başlangıç denetimi](docs/TECHNICAL_AUDIT.md) · [Güvenlik](docs/SECURITY.md) · [Testler](docs/TEST_REPORT.md) · [Benchmark](docs/BENCHMARKS.md) · [RAG değerlendirmesi](docs/RAG_EVALUATION.md) · [Değişiklikler](docs/CHANGELOG.md) · [Nihai rapor](docs/FINAL_ENGINEERING_REPORT.md)

Yeni indeksler `snapshot.davx` biçiminde yazılır; eski `vektorler.bin` ve `parcalar.json` çiftinin okuma desteği sürer.
