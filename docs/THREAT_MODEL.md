# Tehdit modeli

| Güven sınırı | Korunan varlık | Denetim | Kalan risk |
|---|---|---|---|
| Harici ağ → TCP | Servis ve donanım | Loopback bind | Yerel işlemler porta erişebilir; HTTP hesap, NDJSON CLI anahtarı ister |
| Başka Windows kullanıcısı → CLI / veri | Ortak korpus, hesap dosyası, anahtarlar | `veri/` ACL'i yalnızca kullanıcı + SYSTEM, CLI anahtarı bu klasörde | Yönetici yetkisi ve aynı kullanıcının kötü amaçlı süreçleri |
| Tarayıcı kökeni → HTTP | Oturum ve hesap işlemleri | Host, Origin, SameSite, yönetici denetimi | Uygulama kökeninde XSS tam CSP olmadan tehlikelidir |
| Hesap → başka hesap | Sohbet ve profil | Oturumdan alınan kullanıcı kimliği, hatalı giriş kilidi, 24 saatlik oturum rotasyonu | Windows dosya erişimi uygulama kimliğinden bağımsızdır; deneme sayaçları yeniden başlatmada sıfırlanır |
| İstemci geçmişi → model | Konuşma bağlamı | Asistan mesajlarında HMAC-SHA256 imzası, kullanıcı kimliğine bağlı | Kullanıcı kendi mesajlarıyla yine istem enjeksiyonu deneyebilir |
| Belge → model | RAG bağlamı | Alıntı çerçevesi, kaynak numarası ve pasaj | Prompt injection ve yanlış iddialar mümkün |
| Bozuk PDF → servis | Erişilebilirlik | Ayrı alt süreçte ayrıştırma, 60 sn süre sınırı | Alt sürecin bellek kullanımı sınırlanmaz (Job Object kotası yok) |
| Dosya sistemi → mmap | Vektör ve kaynak eşleşmesi | Tek snapshot, sınır ve SHA-256 | Dış süreçlerin dosyayı yerinde değiştirmesi desteklenmez |
| İstemci → worker | İşçi ve bellek | Bağlantı, çerçeve, kuyruk, cevap kanalı sınırları | Native çağrı içinde iptal gecikebilir |
| Native çıkarım → sunucu | Erişilebilirlik | Bekçi süreci: çökünce artan beklemeyle yeniden başlatma, 2 dk'da 5 çökmede durma | Çökme anındaki cevap kesilir; yeniden başlatma modelleri yeniden yükler (~3–7 sn) |

Kullanıcı hesabı, yerel makinede kötü amaçlı bir işletim sistemi sürecinden veya yönetici yetkisinden izolasyon sağlamaz. Özel belge kasası ve şifreleme ayrı anahtar yönetimi, ACL ve veri taşıma tasarımı gerektirir.
