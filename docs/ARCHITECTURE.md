# Mimari

Yakamoz AI, Windows üzerinde yerel çalışan Rust 2024 uygulamasıdır. Web arayüzü yürütülebilir dosyaya gömülür. CLI ve web aynı TCP portunu paylaşır.

| Bileşen | Sorumluluk |
|---|---|
| main, istemci | CLI seçenekleri, yerel arama ve NDJSON istemcisi |
| servis, http, protokol | TCP kabulü, HTTP/1.1 ayrıştırma, JSON/NDJSON ve SSE, FIFO iş kuyruğu |
| hesap, dosya | Argon2id, oturum ve sohbet kayıtları, kalıcı dosyanın geçici dosyadan yayımlanması |
| llm, gomme | llama.cpp sarmalayıcıları, GGUF yükleme, tokenizer, bağlam ve çıkarım |
| belge, rag, depo | PDF/TXT/MD, 900 karakter hedefli ve 150 karakter örtüşmeli parçalar, embedding, mmap, kaynak seçimi ve istem |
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

Kabul thread'i en fazla 32 bağlantı thread'ine izin verir. Her bağlantı en fazla bir çıkarımı takip eder. Worker GPU, embedding oturumu ve mmap üzerinde tek sahibidir. Aynı üretim modeli yeniden kullanılır, başka modele geçerken eski model düşürülür. Dosya izleyici ilgili değişiklikleri kapasitesi bir olan işaret kanalına aktarır ve iki saniye sessizlik bekler. Kuyruk ve yanıt kanalları sınırlıdır.

Web isteğinde kimlik ve kişilik oturumdan alınır. Kriz kontrolü yerel ve sabittir. Görsel ve belge ekleri ayrı çıkarım yolları kullanır. Ders notu yolunda sorgu gömülür, cosine eşik süzgeci uygulanır, bağlam hazırlanır ve çıktı akıtılır. Sayfa aralığı snapshot metadata'sından gelir. CLI aramada deneysel BM25, vektör sıralaması ve RRF vardır.

Yakamoz'a ait uygulama bileşenleri TCP sunucusu, protokol yönlendirme, iş zamanlaması, indeks biçimi/taraması, RAG orkestrasyonu ve arayüzdür. llama.cpp, llama-cpp-2 ve mtmd çıkarımı sağlar. memmap2 eşleme, pdf-extract PDF çıkarımı, notify dosya olayları, argon2 parola özeti, serde JSON ve ctrlc kapanış bildirimi sağlar. GGUF model ağırlıkları hazır dil ve embedding modelleridir.
