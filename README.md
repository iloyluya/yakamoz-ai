# Ders Asistanı

İnternet bağlantısı olmadan çalışan ve ders notlarına dayanarak soru cevaplayan bir yapay zeka asistanı. Rust ile yazıldı.

Öğrenci bir soru sorar. Sistem cevabı ilgili ders notlarından bulur, yerel bir dil modeliyle Türkçe cevap üretir ve hangi PDF'in hangi sayfasından yararlandığını gösterir. Notlarda olmayan sorulara cevap uydurmaz.

## Mimari

```
 Tarayıcı ──HTTP/SSE──┐
                      ├──> TCP :7878 ──> bağlantı thread'leri ──kuyruk──> ÇIKARIM İŞÇİSİ (tek thread)
 Komut satırı ─NDJSON─┘     (ilk bayta bakarak                          ├─ bge-m3 (gömme)
                             protokol ayırt edilir)                     ├─ Qwen2.5-7B (GPU)
                                                                        └─ vektör deposu (mmap)
 notlar/ klasörü ──(ReadDirectoryChangesW)──> dosya izleyici thread ──"yeniden indeksle"──┘
```

| Modül | Görevi |
|---|---|
| `belge.rs` | PDF, TXT ve MD dosyalarından sayfa sayfa metin çıkarır, metni örtüşen parçalara böler |
| `gomme.rs` | Metni 1024 boyutlu anlam vektörüne çevirir (bge-m3, llama.cpp ile) |
| `depo.rs` | Kendi binary formatımızla vektör deposu. Dosya `mmap` ile belleğe eşlenir, yazma işlemi atomiktir |
| `rag.rs` | İlgili parçaları bulur, istemi kurar, artımlı indeksleme yapar |
| `llm.rs` | Yerel dil modeliyle token token cevap üretir; iptal edilebilir, Çince token'lar yasaklı |
| `servis.rs` | Arka plan servisi: thread'ler, iş kuyruğu, dosya izleme, düzgün kapanma |
| `protokol.rs` | İstemci ile servis arasındaki satır başına bir JSON (NDJSON) protokolü |
| `http.rs` | Elle yazılmış HTTP/1.1 sunucusu, Server-Sent Events, güvenli dosya yükleme |
| `istemci.rs` | Komut satırı istemcisi |
| `web/index.html` | Web arayüzü. Dış kaynak kullanmaz, programın içine gömülüdür |

## Kullanılan sistem programlama kavramları

- **Süreçler arası iletişim (IPC):** TCP soketleri, kendi uygulama protokolümüz (NDJSON) ve HTTP/1.1
- **Eşzamanlılık:** her bağlantıya bir thread (thread-per-connection), tek tüketicili iş kuyruğu (üretici-tüketici modeli), `mpsc` kanalları, kilitsiz atomik sayaçlar
- **Bellek eşlemeli dosyalar:** vektör deposu `mmap` ile açılır, sayfalar ihtiyaç oldukça diskten gelir (demand paging)
- **Dosya sistemi olayları:** klasörü sürekli taramak yerine işletim sistemi bildirimleri (`ReadDirectoryChangesW` / `inotify`), 2 saniyelik debounce
- **Dayanıklı yazma:** önce geçici dosyaya yazılır, `fsync` ile diske aktarılır, sonra `rename` ile atomik olarak yerine konur
- **İptal:** istemci bağlantıyı koparırsa kanal kapanır ve GPU'daki üretim durur
- **Sinyal işleme:** Ctrl+C ile düzgün kapanma (bloklanmış `accept` çağrısı uyandırılır)
- **Güvenlik:** servis yalnızca 127.0.0.1'i dinler, dizin atlama (path traversal) engellenir, boyut sınırları vardır
- **Donanım:** CUDA ile GPU hızlandırma, 4-bit quantization ile 7B modelin 6 GB'lık ekran kartı belleğine sığdırılması

## Kurulum ve çalıştırma

Gereksinimler: Rust, Visual Studio C++ Build Tools, CMake. GPU için ayrıca CUDA Toolkit gerekir.

```powershell
.\derle.ps1           # GPU destekli derleme (.\derle.ps1 -Cpu ile sadece CPU)
.\derle.ps1 -Test     # birim testleri
.\baslat.ps1          # servisi başlatır ve tarayıcıda http://127.0.0.1:7878 adresini açar
```

Modeller `../models/` klasöründe durur: `qwen2.5-7b-instruct-q4_k_m.gguf` ve `bge-m3-Q8_0.gguf`. Ders notları `../notlar/` klasörüne konur; servis yeni dosyaları otomatik olarak indeksler.

Komut satırı kullanımı:

```
ders_asistani servis              # arka plan servisini başlatır
ders_asistani sor "Big-O nedir?"  # servis varsa ona bağlanır, yoksa yerel modda çalışır
ders_asistani durum               # servis istatistiklerini gösterir
ders_asistani ara "hanoi"         # sadece anlamsal arama yapar
ders_asistani indeksle            # notları yeniden indeksler
```

## Ölçümler (RTX 3050 6 GB, i7-13700H)

| Durum | Süre |
|---|---|
| Modellerin yüklenmesi (servis başlangıcında bir kez) | ~8 sn |
| Cevap, 7B model, GPU | 2,5–12 sn |
| Cevap, 3B model, CPU | ~17–35 sn |
| Notlarda olmayan soru (eşik sayesinde dil modeli hiç çalıştırılmaz) | yalnızca vektör araması kadar sürer |
| 189 sayfalık PDF'in ilk indekslenmesi | ~48 sn |
| Yeni bir not eklenmesi (artımlı indeksleme) | ~1 sn |
| 60 parça içinde vektör araması | <1 ms |

## Not

Windows'ta kullanıcı klasörünün adında Türkçe karakter (İ, ş) olduğunda Visual Studio C++ derleyicisi hata veriyor. Bu yüzden derleme çıktısı `C:\dev\ders-target` klasörüne, Rust kütüphaneleri de `C:\dev\cargo-home` klasörüne yönlendirildi. Ayar [.cargo/config.toml](.cargo/config.toml) dosyasında.

## Teknik belgeler ve denetim

[Mimari](docs/ARCHITECTURE.md) · [Başlangıç denetimi](docs/TECHNICAL_AUDIT.md) · [Güvenlik](docs/SECURITY.md) · [Testler](docs/TEST_REPORT.md) · [Benchmark](docs/BENCHMARKS.md) · [RAG değerlendirmesi](docs/RAG_EVALUATION.md) · [Nihai rapor](docs/FINAL_ENGINEERING_REPORT.md)

Windows GPU derlemesi ASCII Cargo dizinini ve kurulu CUDA Toolkit'i kullanır. CPU için derle.ps1 -Cpu yeterlidir. Sunucu sabit portlu loopback üzerinde çalışır. Kişisel sohbetler hesaba bağlıdır. Ders notları ortak korpustur. Yeni indeksler snapshot.davx biçiminde yazılır. vektorler.bin ve parcalar.json çiftinin okuma desteği sürer.

Deneysel arama örneği: ders_asistani.exe ara "TCP bayt akışı" --hibrit --esik 0.50 --json
