# Mimari

Yakamoz AI, Windows üzerinde yerel çalışan Rust 2024 uygulamasıdır. Web arayüzü yürütülebilir dosyaya gömülür. CLI ve web aynı TCP portunu paylaşır.

| Bileşen | Sorumluluk |
|---|---|
| main, istemci | CLI seçenekleri, yerel arama ve NDJSON istemcisi |
| servis, http, protokol | TCP kabulü, HTTP/1.1 ayrıştırma, JSON/NDJSON ve SSE, FIFO iş kuyruğu |
| hesap, dosya | Argon2id, oturum ve sohbet kayıtları, kalıcı dosyanın geçici dosyadan yayımlanması |
| llm, gomme | llama.cpp sarmalayıcıları, GGUF yükleme, tokenizer, kalıcı bağlam ve önek önbelleği (q8_0 KV, flash attention), toplu gömme |
| imza, profil | Asistan mesajı HMAC imzası; GPU belleğine göre model profili |
| bekci, izin | Servisi alt süreçte izleyip çökünce yeniden başlatan bekçi; veri klasörü ACL'i ve CLI anahtarı |
| belge, rag, depo | PDF/TXT/MD, paragraf/cümle sınırında biten 900 karakter hedefli ve ~150 karakter örtüşmeli parçalar, embedding, mmap, ters indeksli BM25, kaynak seçimi ve istem |
| panel | Bellek içi sınırlı istek akışı, model durumu, NVIDIA ölçümleri |
| web/index.html | Tarayıcı SSE tüketimi, hesap ve sohbet, WebGL deniz animasyonu |

~~~mermaid
flowchart LR
    T[Loopback TCP] --> P{İlk bayt}
    P --> H[HTTP ve hesap]
    P --> N[NDJSON CLI]
    H --> Q[8 iş kapasiteli FIFO]
    N --> Q
    D[Dosya izleyici] --> Q
    Q --> I[Tek çıkarım thread'i]
    I --> M[Embedding ve bir üretim modeli]
    I --> V[Snapshot mmap]
    I --> S[SSE veya NDJSON]
~~~

Süreçler: `bekci` komutu servisi bir alt süreç olarak başlatır ve çıkış kodunu bekler; servis native bir çökmeyle biterse 1, 2, 4 ... en çok 30 sn bekleyip yeniden başlatır, 2 dakikada 5 çökmede vazgeçer. Servis, bekçinin tuttuğu stdin borusu kapanınca (bekçi öldü) düzgünce kapanır. PDF'ler servisin kendi exe'sinin gizli `pdf-coz` alt komutuyla ayrı süreçte çözülür.

Kabul thread'i en fazla 32 bağlantı thread'ine izin verir. Worker kuyruktaki soruları indekslemeden önce alır; indeksleme yalnızca kuyruk boşken başlar. Başlamış bir indeksleme her 16 parçalık gömme grubundan önce kuyruğa bakar; soru gelmişse o ana kadar gömülen parçalarla kısmi bir snapshot yazar ve soruya geçer. Kısmi indeks aranabilir (ders durumu `kismi`), kalan parçalar işçi boşalınca önbellekten devam ederek eklenir. Her turda en az bir grup işlendiği için art arda gelen sorular indekslemeyi durduramaz. Her bağlantı en fazla bir çıkarımı takip eder. Worker GPU, embedding oturumu ve mmap üzerinde tek sahibidir. Aynı üretim modeli yeniden kullanılır, başka modele geçerken eski model düşürülür. Dosya izleyici ilgili değişiklikleri kapasitesi bir olan işaret kanalına aktarır ve iki saniye sessizlik bekler. Kuyruk ve yanıt kanalları sınırlıdır.

Web isteğinde kimlik ve kişilik oturumdan alınır. Kriz kontrolü yerel ve sabittir. Görsel ve belge ekleri ayrı çıkarım yolları kullanır. Mesaj bir kez gömülür; aynı vektör anlamsal kriz kontrolünde, hızlı sohbet/bilgi sınıflandırmasında ve aramada kullanılır. Ders notu yolunda vektör ve BM25 sıralaması RRF ile birleşir, cosine eşik süzgeci uygulanır (tüm sorgu terimlerini içeren parçalarda 0,10 gevşek), kanıt seçilir, bağlam hazırlanır ve çıktı akıtılır. Sayfa aralığı snapshot metadata'sından gelir. Geçmişteki asistan mesajlarının imzası, iş kuyruğa alınmadan doğrulanır.

Yakamoz'a ait uygulama bileşenleri TCP sunucusu, protokol yönlendirme, iş zamanlaması, indeks biçimi/taraması, RAG orkestrasyonu ve arayüzdür. llama.cpp, llama-cpp-2 ve mtmd çıkarımı sağlar. memmap2 eşleme, pdf-extract PDF çıkarımı, notify dosya olayları, argon2 parola özeti, serde JSON ve ctrlc kapanış bildirimi sağlar. GGUF model ağırlıkları hazır dil ve embedding modelleridir.
