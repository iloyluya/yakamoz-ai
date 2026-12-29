# Tehdit modeli

| Güven sınırı | Korunan varlık | Denetim | Kalan risk |
|---|---|---|---|
| Harici ağ → TCP | Servis ve donanım | Loopback bind | Yerel işlemler porta erişebilir |
| Tarayıcı kökeni → HTTP | Oturum ve hesap işlemleri | Host, Origin, SameSite, yönetici denetimi | Uygulama kökeninde XSS tam CSP olmadan tehlikelidir |
| Hesap → başka hesap | Sohbet ve profil | Oturumdan alınan kullanıcı kimliği | Windows dosya erişimi uygulama kimliğinden bağımsızdır |
| İstemci geçmişi → model | Konuşma bağlamı | Asistan mesajlarında HMAC-SHA256 imzası, kullanıcı kimliğine bağlı | Kullanıcı kendi mesajlarıyla yine istem enjeksiyonu deneyebilir |
| Belge → model | RAG bağlamı | Alıntı çerçevesi, kaynak numarası ve pasaj | Prompt injection ve yanlış iddialar mümkün |
| Dosya sistemi → mmap | Vektör ve kaynak eşleşmesi | Tek snapshot, sınır ve SHA-256 | Dış süreçlerin dosyayı yerinde değiştirmesi desteklenmez |
| İstemci → worker | İşçi ve bellek | Bağlantı, çerçeve, kuyruk, cevap kanalı sınırları | Native çağrı içinde iptal gecikebilir |
| Native çıkarım → sunucu | Erişilebilirlik | Tek üretim modeli, iş hatalarının dönüşü | Native crash tüm süreci kapatabilir |

Kullanıcı hesabı, yerel makinede kötü amaçlı bir işletim sistemi sürecinden veya yönetici yetkisinden izolasyon sağlamaz. Özel belge kasası ve şifreleme ayrı anahtar yönetimi, ACL ve veri taşıma tasarımı gerektirir.
