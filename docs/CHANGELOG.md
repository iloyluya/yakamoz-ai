# Değişiklikler

## Dersler ve cevap akışı

- Ders kataloğu: yönetici ders açar, öğretmen ve öğrenci ekler. Her dersin kendi notları, indeksi ve sohbetleri vardır. Öğrenci okur, öğretmen ve yönetici belge yükler.
- Derse yüklenen belge ve dersin kendisi silinebilir. Ders silinince notları, indeksi ve o dersteki sohbetler kaldırılır. İndeksleme sürerken ders silinmez.
- Hesap silinince ders üyelikleri de kaldırılır.
- Kanıt seçimi: aday pasajlardan soruyu doğrudan cevaplayan en fazla ikisi ayrı, kısa bir model çağrısıyla seçilir. Cevap yalnızca bu pasajlarla üretilir, kaynak işaretlerini kod ekler.
- Ders cevabı yine parça parça akar. `A[1]` gibi köşeli parantezli ifadeler içeren cevaplar atılmaz, arayüzde kaynak rozetine dönüşmez.
- Ders sohbetinde notlar soruyu cevaplamıyorsa "bulamadım" denir. Genel sohbette ise genel bilgiyle, uyarıyla cevap verilir.
- Benzerlik eşiği 0,50. Asıl eleme kanıt seçiminde yapılır.
- Hitap filtresi (`hitap.rs`): model talimata rağmen "kendinizi toparlayın" gibi resmi kalıplara kayıyordu. Kullanıcıya giden her cevap artık akış sırasında kelime kelime "sen" diline çevrilir: zamirler (size → sana), -iniz / -sınız ekleri (yapabilirsiniz → yapabilirsin, kitabınıza → kitabına) ve sık çoğul emirler (bakın → bak). Kod blokları ve "deniz", "yalnız" gibi kelimeler değişmez.
- Konuşma bağlamı: sınıflandırıcı artık son konuşma turunu da görüyor. Kaynaklı bir cevabın ardından gelen devam sorusu ("örnek verir misin") kuralla ders sorusu sayılıyor. Devam sorularında not araması önceki kullanıcı mesajıyla birlikte yapılıyor, sonuç çıkmazsa mesajın kendisiyle tekrar deneniyor. Kısa sohbet mesajlarında ("evet", "motor sürmek") modele neye cevap verildiği hatırlatılıyor. Modele giden geçmişten kaynak işaretleri çıkarılıyor; sohbet modeli artık notsuz cevabın sonuna "[1]" yazmıyor.
- Cevap filtresi, istemdeki parantezli notları taklit eden "(Bu cevap ...)" satırlarını ayıklıyor.
- `cargo fmt` ile standart biçim, clippy uyarısız.

## Güvenlik ve dayanıklılık

- HTTP framing, Host ve Origin doğrulaması, boyut sınırları ve loopback bağlama.
- 32 bağlantı, 8 bekleyen iş ve 32 parçalık cevap kanalı. Kuyruk doluluğu ve çıkarım süre sınırı.
- Hesap güncellemelerinde disk yazımı başarılı olduğunda bellek durumunu yayımlama. Parola işlemi eşzamanlılık kotası.
- SHA-256 özetli mmap snapshot ve önceki biçim için okuma desteği. Ortak korpusa yönetici yazma yetkisi.
- RAG kaynak kimlikleri için göreli yol, metadata değişiminde güncelleme ve pasaj gösterimi.
- Deneysel CLI hibrit arama, JSON çıktı ve RAG değerlendirme betiği.
- Gözlemden ham soru kaldırıldı. Başarı, hata, iptal, ilk parça ve gecikme metrikleri. Deniz animasyonu kapatma ve çıkarım sırasında yaklaşık 8 FPS.
- Regresyon testleri ve izole sentetik yük deneyi.
