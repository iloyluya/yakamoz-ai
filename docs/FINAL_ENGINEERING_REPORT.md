# Nihai mühendislik raporu

## 1. Başlangıç durumu

Rust 2024 uygulaması elle yazılmış HTTP/NDJSON sunucusunu, yerel llama.cpp çıkarımını ve mmap tabanlı RAG deposunu birleştiriyordu. Başlangıçta 22 GPU bağlantılı birim testi geçiyordu. İş kuyruğunun, ağ okumasının ve snapshot yayımlamanın güven sınırları eksikti.

## 2. Doğrulanan problemler

Sınırsız bağlantı ve kuyruk, kontrol öncesi satır tahsisi, belirsiz HTTP çerçeveleme, iki ayrı indeks dosyasının farklı zamanda yazılması, metadata değişse de önbellekten dolayı indeksin güncellenmemesi ve panel/konsolda soru metni. Başlangıç satır numaraları [teknik denetimde](TECHNICAL_AUDIT.md).

## 3. Kritik güvenlik yüzeyi

Öncelikli bulgular loopback dışında bağlanma olasılığı, Host/Origin doğrulaması, hesaplı web kullanıcılarının ortak korpusa yazabilmesi ve kaynak tüketimi. Yerel NDJSON ve dosya ACL'leri [tehdit modelinde](THREAT_MODEL.md) açık kalan sınırlardır.

## 4. Düzeltilen hatalar

HTTP/NDJSON framing ve süreler, indeks taşma/bütünlük denetimi, atomik hesap güncellemesi, dosya izleyici olay baskısı, model yükleme hatasında panel durumu ve kaynak adının aynı isimli alt dizin belgelerinde belirsizliği.

## 5. Eklenen özellikler

Kuyruk ve bağlantı sınırı, istek ömrü/kooperatif iptal, kaynak pasajı, atıf numarası kontrolü, CLI hibrit arama ve RAG deney betiği, animasyon seçeneği, panel gecikme yüzdelikleri, sentetik benchmark ve izole smoke.

## 6. Yeniden kullanılmaya devam eden bileşenler

FIFO, tek çıkarım thread'i ve tek üretim modeli residency, llama.cpp, NDJSON/SSE, mmap, artımlı embedding, hesaplar, yedi kişilik, WebGL deniz ve kriz desteği.

## 7. Değiştirilen dosyalar

Rust tarafında belge, depo, dosya, hesap, HTTP, main, panel, protokol, RAG ve servis. Arayüz web/index.html. Kullanım README, raporlar docs, deney ve smoke scripts dizininde.

## 8. Mimari değişiklikler

Bounded producer–consumer, soket/iş zaman bütçeleri, ayrı yayınlama yardımcısı ve v2 tek nesil snapshot eklendi. İşçi ile sunucu aynı süreçte. Depo ve protokoller Yakamoz'un mevcut tasarımını kullanır.

## 9. Önceki ve sonraki ölçümler

Tam sıralama ve kısmi seçim aynı girdide karşılaştırıldı. 100.000 satırda ayrıştırılmış deney 67,0 ve 65,1 ms verdi. Uygulama yolunda kısmi seçim kararlı kazanç göstermedi. Tam sıralama üretimde kaldı. Yeni yerel servis, 25 eşzamanlı durum isteğinin tümünü yanıtladı, 50 istekten 32'sini kabul etti. Qwen2.5-3B Q4_K_M CPU denemesinde ilk SSE parçası cold 6.448 ms, warm 4.947 ms ölçüldü. Eski servis için eşlenik uçtan uca ölçüm yoktur. [Benchmark](BENCHMARKS.md)

## 10. Testler

31 test, ayrı 100.000 vektör benchmark'ı, izole smoke ve gerçek CPU cold/warm çıkarımı geçti. GPU bağlantılı Cargo check, Clippy ve alternatif hedefte release build geçti. Format kontrolünde mevcut biçim farkları ve Clippy'de iki mevcut uyarı kaldı. [Test raporu](TEST_REPORT.md)

## 11. Çözülemeyen problemler

Bu rapor ilk denetim turunu anlatır. Sonraki turlarda çözülenler: bekçi süreciyle native çökmeden sonra yeniden başlatma, PDF'lerin ayrı süreçte çözülmesi, ACL'li veri klasörüne dayanan CLI anahtarı (Windows kullanıcısı sınırı), oturum rotasyonu ve hatalı giriş kilidi, kesilebilir indeksleme ve etiketli setle eşik çapraz doğrulaması (bkz. [CHANGELOG](CHANGELOG.md)). Hâlâ açık: native prefill iptali ve özel dosya kasası. Tam Chaos Lab, model-aware scheduler, adaptif katman/KV yönetimi ve kalıcı hafıza uygulanmadı.

## 12. Sınırlamalar

Panel ilk akış parçasını ölçer. Bu ölçüm gerçek tokenizer token süresinden ve tarayıcıya teslimden farklıdır. Başarı yüzdelikleri yerel sınırlı örneklem. Kaynak numarası ve pasaj denetimi semantik iddia doğrulaması içermez. Bütünlük özeti snapshot yetkilendirmesi veya disk şifreleme sağlamaz.

## 13. Geriye dönük uyumluluk

V1 indeks okunabilir, yeni yazımlar v2 snapshot kullanır ve v1 dosyaları kalır. Mevcut hesap ve sohbet JSON şekli korunur. Legacy Windows ağ kapanışının yazma yönünü önce kapatma davranışı korunur. HTTP yazma istemcileri artık aynı Origin göndermeli. Tam HTTP/1.1 ve Host zorunlu, ortak notlara web üzerinden sadece yönetici yazabilir. CLI'nin eski vector-only arama davranışı varsayılan.

## 14. Teknik borç

Merkezi erişim politikası, ayrı cevap ve indeksleme işçisi, tam CSP, gömme modelinin imzasını snapshot'a bağlama, dosyaların dış süreçler tarafından değiştirilmesine karşı OS sınırı ve tarayıcı testleri.

## 15. Akademik yayın potansiyeli

Sistem programlama katkısı özel TCP/IPC ve atomik mmap deposuyla gösterilebilir. Akademik iddia için etiketli ders verisi, tekrar üretilebilir model/offload ölçümleri, RAG değerlendirmesi ve FIFO/alternatif zamanlayıcı deneyleri gerekir.

## 16. Sonraki geliştirme aşamaları

Tehdit modeli ve ölçüm altyapısı temel alınarak SID tabanlı IPC, mock çıkarım işçisi ve process izolasyonu, ardından 6 GB VRAM bütçe deneyleri ve etiketli RAG karşılaştırması. [Yol haritası](DEVELOPMENT_ROADMAP.md)

## Teknik puanlar

Puanlar mühendislik değerlendirmesidir. Ölçüm yapılmayan alanlara performans veya doğruluk kredisi verilmedi.

| Kategori | /100 | Gerekçe |
|---|---:|---|
| Sistem programlama | 83 | Özel TCP, iki çerçeveleme, bounded IPC, mmap ve Windows FIN testi |
| Rust kod kalitesi | 73 | RAII, checked arithmetic ve sonuç yönetimi güçlü. Format farkı ve karmaşık RAG çağrıları sürüyor |
| Yazılım mimarisi | 72 | Modül ayrımı ve tek sahiplik iyi. Sunucu ve native worker aynı süreçte |
| Yapay zekâ mühendisliği | 68 | Yerel görüntü, embedding ve kaynak zinciri. Kalibrasyon ve iddia doğrulaması sınırlı |
| Siber güvenlik | 66 | Loopback, aynı Origin, Argon2id ve yetki testleri. Yerel IPC kimliği ve kasası eksik |
| Performans | 63 | 100.000 vektöre kadar tarama ve kısa ağ yükü ölçüldü. Model ve VRAM performansı belirsiz |
| Hata toleransı | 63 | Atomik yazım, süreler ve kuyruk taşma yönetimi. Native crash ortak süreçte |
| Test kapsamı | 69 | 31 birim ve regresyon testi ile izole smoke. GPU, fuzz ve tarayıcı kapsamı eksik |
| Akademik özgünlük | 74 | Öğrenci projesi için özel indeks ve protokol. Araştırma katkısı deneyle ayrıştırılmalı |
| Sektörel özgünlük | 56 | Yerel RAG ve SSE yaygın. Ürünün özel zamanlama ve kurtarma katkısı henüz kapsamlı ölçülmedi |
| Ürünleşme potansiyeli | 66 | Tek exe ve yerel arayüz. Güvenli güncelleme, kurtarma ve donanım matrisi eksik |
| Bakım yapılabilirlik | 72 | Sınırlı bağımlılıklar ve belge seti. Servis akışı ile native yaşam döngüsü daha fazla test gerektiriyor |
