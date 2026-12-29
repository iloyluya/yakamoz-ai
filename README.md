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

Bir ders sorusunun yolu: (devam sorularında "peki bunu nasıl önlerim" önceki mesajla birleştirilir) → anlamsal + kelime araması (eşik 0,45, etiketli ders setiyle seçildi) → kısa bir model çağrısıyla soruyu doğrudan cevaplayan en fazla iki pasajın seçilmesi → cevabın yalnızca bu pasajlarla üretilip akması → kaynak işaretlerinin kod tarafından eklenmesi.

| Modül | Görevi |
|---|---|
| `belge.rs` | PDF, TXT ve MD dosyalarından sayfa sayfa metin çıkarır (PDF'ler süre sınırlı ayrı bir alt süreçte çözülür), metni paragraf/cümle sonunda biten örtüşen parçalara böler |
| `gomme.rs` | Metni 1024 boyutlu anlam vektörüne çevirir (bge-m3, llama.cpp ile); indekslemede 16 metne kadar tek decode çağrısında toplu gömme |
| `depo.rs` | Kendi ikili biçimimizle vektör deposu. `mmap` ile açılır, SHA-256 ile denetlenir, atomik yazılır; gömme modeli kimliğini saklar, kelime araması için ters indeks kurar |
| `rag.rs` | Hibrit arama (vektör + BM25), kanıt seçimi, istemler, gömmeyle hızlı sohbet/bilgi sınıflandırması, kriz algılama (kelime + anlamsal, dolaylı ifadeler dahil), artımlı ve kesilebilir indeksleme |
| `llm.rs` | Yerel dil modeliyle token token cevap üretir. Bağlam ve KV önbelleği kalıcıdır: ortak istem öneki tekrar hesaplanmaz; KV q8_0, flash attention açık. İptal edilebilir, Çince/Kiril/Arap token'lar yasaklı |
| `imza.rs` | Asistan cevaplarının HMAC-SHA256 imzası: istemcinin geçmişe uydurduğu asistan mesajları modele verilmez |
| `profil.rs` | Donanım profili: GPU belleği yetersizse ya da GPU yoksa tek 3B modele geçer |
| `bekci.rs` | Bekçi: servisi alt süreçte çalıştırır, native bir çökmede (llama.cpp/CUDA) artan beklemeyle yeniden başlatır; bekçi ölürse servis kendini kapatır |
| `izin.rs` | Veri klasörü sınırı: bağlantı (junction) denetimi, ACL'in yalnızca kullanıcı + SYSTEM'e daraltılması, CLI anahtarı |
| `hitap.rs` | Cevap filtresi: "siz" hitabını akış sırasında "sen"e çevirir ("yapabilirsiniz" → "yapabilirsin"), istemdeki notları taklit eden parantezli satırları ayıklar; kod bloklarına dokunmaz |
| `servis.rs` | Arka plan servisi: thread'ler, iş kuyruğu, model takası, ders indeksleme, dosya izleme, düzgün kapanma |
| `dersler.rs` | Ders kataloğu, öğretmen/öğrenci rolleri, ders belgeleri ve indeks durumu |
| `hesap.rs` | Hesaplar, oturumlar (24 saatte bir rotasyon), hatalı giriş kilidi ve sohbet kayıtları |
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
- **Süreç yönetimi ve hata izolasyonu:** bekçi süreci servisi alt süreç olarak izler ve çökünce yeniden başlatır (çökme döngüsü sınırı); servis bekçinin ölümünü stdin borusunun kapanmasından anlar. PDF ayrıştırma süre sınırlı ayrı bir alt süreçte çalışır, takılırsa öldürülür
- **Erişim denetimi:** veri klasörünün ACL'i (`icacls`) yalnızca servisi çalıştıran Windows kullanıcısına ve SYSTEM'e daraltılır; CLI bu sınıra dayanan bir anahtarla kimlik kanıtlar
- **Güvenlik:** sadece 127.0.0.1, Host/Origin denetimi, boyut sınırları, dizin atlama ve bağlantı (symlink) koruması, rol tabanlı ders erişimi
- **Donanım:** CUDA ile GPU hızlandırma, 4-bit nicemleme ile 7–8B modellerin 6 GB ekran kartı belleğine sığdırılması

## Kurulum ve çalıştırma

Gereksinimler: Rust, Visual Studio C++ Build Tools, CMake. GPU için ayrıca CUDA Toolkit gerekir.

```powershell
.\derle.ps1           # GPU destekli derleme (.\derle.ps1 -Cpu ile sadece CPU)
.\derle.ps1 -Test     # birim testleri
.\baslat.ps1          # servisi bekçi altında başlatır ve tarayıcıda http://127.0.0.1:7878 adresini açar
node scripts/davranis.mjs C:\dev\ders-target\release\ders_asistani.exe   # davranış regresyonu (gerçek modeller)
node scripts/olcum.mjs C:\dev\ders-target\release\ders_asistani.exe 2    # gecikme, cevap uzunluğu, akış hızı ve VRAM ölçümü
python scripts/esik_capraz.py docs/rag_ders_sonuc.csv                     # benzerlik eşiğinin çapraz doğrulaması
```

Donanım profili `--profil otomatik|guclu|hafif` ile seçilir (varsayılan `otomatik`). Otomatik profil `nvidia-smi` ile GPU belleğine bakar: 5,8 GB ve üstünde ders için Qwen2.5-7B, sohbet için Turkish-Llama-8B; altında ya da GPU yoksa tek Qwen2.5-3B (ders ve sohbet aynı model, takas yok). `--model` / `--sohbet-model` verilirse profil onları değiştirmez. İki rol aynı dosyayı gösterirse model bir kez yüklenir.

Modeller `../models/` klasöründe durur:

| Model | Görevi |
|---|---|
| `qwen2.5-7b-instruct-q4_k_m.gguf` | Ders soruları, kanıt seçimi, ekli belgeler |
| `qwen2.5-3b-instruct-q4_k_m.gguf` | Hafif profil: zayıf GPU ya da sadece CPU'da ders + sohbet |
| `turkish-llama-8b-dpo-Q4_K_M.gguf` | Türkçe sohbet |
| `gemma-3-4b-it-Q4_K_M.gguf` + `gemma-3-4b-mmproj-f16.gguf` | Resim anlama |
| `bge-m3-Q8_0.gguf` | Metni vektöre çevirme |

Ortak ders notları `../notlar/` klasörüne konur; servis yeni dosyaları otomatik olarak indeksler. Derslere özel notlar web arayüzünden yüklenir.

Komut satırı kullanımı:

```
ders_asistani servis              # arka plan servisini başlatır
ders_asistani bekci               # servisi bekçi altında başlatır (çökerse yeniden başlar)
ders_asistani sor "Big-O nedir?"  # servis varsa ona bağlanır, yoksa yerel modda çalışır
ders_asistani durum               # servis istatistiklerini gösterir
ders_asistani ara "hanoi"         # sadece arama yapar (--hibrit, --esik, --json)
ders_asistani indeksle            # notları yeniden indeksler
```

Komut satırı istemcisi servise bağlanırken servisin `veri/cli.anahtar` dosyasına yazdığı anahtarı gönderir. Dosyayı yalnızca servisi çalıştıran Windows kullanıcısı okuyabildiği için başka bir kullanıcının süreci CLI protokolünü kullanamaz.

## Ölçümler (RTX 3050 6 GB, i7-13700H)

| Durum | Süre |
|---|---|
| Servisin hazır olması (gömme modeli + indeks) | ~2,6 sn |
| Ders sorusu, ilk parça (kanıt seçimi dahil) | ~1 sn |
| Ders sorusu, cevabın tamamı | ~3 sn (akış ~107 karakter/sn) |
| Sohbet mesajı, ilk parça / tamamı | ~1 sn / ~3,5 sn |
| Sohbet ve ders modeli arasında takas | ~2,5 sn (geçişli konuşmada ilk parça ~2,5 sn) |
| İndeksleme sürerken gelen soru | indeksleme kesilir, soru en fazla bir gömme grubunu bekler |
| Tepe GPU belleği | 5,7 GB |
| 189 sayfalık ders notlarının sıfırdan indekslenmesi | ~4 sn |
| Yeni bir not eklenmesi (artımlı indeksleme) | ~1 sn |
| 73 parça içinde vektör araması | <1 ms |

Ayrıntı ve önce/sonra karşılaştırması: [BENCHMARKS](docs/BENCHMARKS.md).

## Not

Windows'ta kullanıcı klasörünün adında Türkçe karakter (İ, ş) olduğunda Visual Studio C++ derleyicisi hata veriyor. Bu yüzden derleme çıktısı `C:\dev\ders-target` klasörüne, Rust kütüphaneleri de `C:\dev\cargo-home` klasörüne yönlendirildi. Ayar [.cargo/config.toml](.cargo/config.toml) dosyasında.

## Teknik belgeler

[Mimari](docs/ARCHITECTURE.md) · [Başlangıç denetimi](docs/TECHNICAL_AUDIT.md) · [Güvenlik](docs/SECURITY.md) · [Testler](docs/TEST_REPORT.md) · [Benchmark](docs/BENCHMARKS.md) · [RAG değerlendirmesi](docs/RAG_EVALUATION.md) · [Değişiklikler](docs/CHANGELOG.md) · [Nihai rapor](docs/FINAL_ENGINEERING_REPORT.md)

Yeni indeksler `snapshot.davx` biçiminde yazılır; eski `vektorler.bin` ve `parcalar.json` çiftinin okuma desteği sürer.
