# Yakamoz AI teknik denetimi

Satır numaraları başlangıç kaynak ağacına aittir. Sınıflandırma, yerel uygulamanın veri bütünlüğü ve erişilebilirliği üzerindeki etkiyi esas alır.

| Öncelik | Konum | Neden ve etki | Çözüm |
|---|---|---|---|
| HIGH | servis.rs:172,215–260 | Adres doğrudan bind ediliyor. NDJSON hesap denetimine uğramadan ortak indeksi kullanıyor. | Dinlemeyi loopback ile sınırla. CLI için ayrı güven sınırı tanımla. |
| HIGH | http.rs:135–177 | Başlık sınırı satır belleğe alındıktan sonra kontrol ediliyor. HTTP çerçeveleme kuralları gevşek ve Host/Origin doğrulaması yok. | Okumayı önceden sınırla ve katı çerçeveleme kullan. |
| HIGH | servis.rs:144,187–199; protokol.rs:158–164 | İş kuyruğu, bağlantı thread'leri ve NDJSON satır okuması sınırsız. Bellek ve thread tüketimi denetlenmiyor. | Bounded queue, bağlantı kotası ve okuma/yazma süre sınırı. |
| HIGH | depo.rs:27–52,84 | Parça ve vektör dosyaları ayrı yayımlanıyor. Yazma hatası veya çökme aynı sayıda fakat farklı nesil verileri eşleştirebilir. Boyut hesabı taşabilir. | Tek nesil snapshot, checked arithmetic ve eski format okuyucu. |
| HIGH | http.rs:108–127,364–381 | Ortak belge köküne her hesap yazabiliyor. Sabit geçici ad eşzamanlı yazımları karıştırabilir. | Ortak korpusta yönetici yazma yetkisi ve benzersiz geçici dosya. |
| HIGH | servis.rs:85–93,321–328 | Ham soru özeti panel ve stderr üzerinden yayılıyor. | Yalnızca iş türü ve ölçüm bilgilerini tut. |
| MEDIUM | servis.rs:300–336,426; llm.rs:67–319 | Bağlantı kopması üretim sırasında kanal gönderiminden anlaşılabiliyor. Kuyrukta, prefill ve native çağrılarda gecikme var. | İstek ömrünü takip et ve native çağrılar için süreç izolasyonunu değerlendir. |
| MEDIUM | rag.rs:501–525; servis.rs:407–510 | Sabit eşik ve bağlam seçiminden dönen kaynaklar iddia doğrulaması sağlamıyor. | Etiketli karşılaştırma, pasaj ve sayfa kontrolü. |
| MEDIUM | servis.rs:364–399 | Tek üretim modeli residency sağlıyor. Sabit GPU katman sayısı donanım bütçesine uyarlanamıyor. | Cold/warm ölçümleri sonrası kaynak bütçesi politikası. |
| INFORMATIONAL | hesap.rs:120–355; panel.rs:96–260 | Hesap/oturum ve gözlem altyapısı zaten var. | Mevcut altyapıyı genişlet. |

Başlangıç akışı ve modül sorumlulukları için [mimariye](ARCHITECTURE.md) bakın.
