# Değişiklikler

## Performans, dayanıklılık ve güvenlik turu (teknik inceleme bulguları)

- Kalıcı çıkarım bağlamı: model başına bir `LlamaContext` tutulur. Sohbet dizisinde (seq 0) önceki istemle ortak önek KV önbelleğinden kullanılır, yalnızca yeni kısım hesaplanır. Sınıflandırma ve kanıt seçimi gibi tek seferlik çağrılar ayrı dizide (seq 1) çalışır ve sohbet önbelleğini bozmaz. Önceden her çağrıda bağlam baştan kuruluyor, tüm istem yeniden işleniyordu.
- KV önbelleği q8_0 (f16'nın yarısı), flash attention açık. Aynı hızda VRAM tepe değeri düştü.
- Uzun geçmişte istem, eski mesajlar ikili arama ile atılarak bağlama sığdırılır (önceden tek tek deneniyordu).
- Ders ve sohbet modeli aynı dosyaysa model bir kez yüklenir, yalnızca kip değişir.
- Gömmeyle hızlı sınıflandırma: SOHBET / BILGI örnek cümleleri açılışta bir kez gömülür. Mesaj açık farkla bir tarafa yakınsa model çağrılmaz; kararsızsa eski model sınıflandırması çalışır. Kısa devam mesajları her zaman modele gider.
- Anlamsal kriz kontrolü: kelime listesine ek olarak, mesajın kriz örneklerine gömme benzerliği 0,85 ve üstündeyse sabit destek mesajı gösterilir.
- Snapshot v3: gömme modelinin kimliği (dosya adı, boyut, ilk 1 MiB SHA-256, parçalama ayarları) indekse yazılır. Model ya da parçalama değişince eski vektörler yeniden kullanılmaz. v2 ve v1 okunur.
- Kelime araması için ters indeks: terim → (parça, sıklık) listesi bir kez kurulur, snapshot özetine göre önbelleğe alınır. Önceden her sorguda tüm parçalar yeniden kelimelere bölünüyordu. Tüm sorgu terimlerini içeren parçalarda benzerlik eşiği 0,10 gevşetilir.
- Toplu gömme: indekslemede 16 metne kadar tek decode çağrısında gömülür (40 metinde 2,2 kat hızlı, vektörler tekli ile aynı).
- Parçalama v2: parçalar mümkünse paragraf, değilse cümle sonunda biter; örtüşme cümle başından başlar. Kimlik değiştiği için indeksler bir kez yeniden kurulur.
- Kuyrukta soru varken ders indekslemesi başlamaz; ders indeksleri işçi boştayken kurulur.
- Asistan mesajı imzası (`imza.rs`): istemcinin geçmişe koyduğu uydurma asistan mesajları atılır (bkz. SECURITY).
- Donanım profili (`profil.rs`, `--profil`): GPU belleği 5,8 GB altındaysa ya da GPU yoksa tek Qwen2.5-3B.
- Talimat yankısı filtresi genişletildi: "(Yalnızca 1)", "(2-4 kısa cümle ...)" gibi istem kısıtları cevaptan ayıklanır.
- Bilerek yapılmayanlar:
  - int8 vektör / HNSW: 73 parçada tam tarama <1 ms, 10.000 parçada ~6 ms; bu ölçekte gereksiz.
  - Reranker ve spekülatif kod çözme: ek model indirmesi gerekir; yol haritasında.
  - Sohbet modelinin ara sıra konuşmada olmayan şeyleri uydurması: 8B modelin sınırı; istemle azaltıldı, kod tarafında çözülemez.
  - Paralel çıkarım dizileri: 6 GB GPU'da tek model ve tek işçi; ikinci dizi KV belleğini ikiye böler.
  - HTTPS: servis yalnızca 127.0.0.1'e bağlanır, trafik makineden çıkmaz.
  - Çıkarım işçisini ayrı süreçte çalıştırmak (native çökme izolasyonu): mimari değişiklik, yol haritasında.
  - Ders indekslemesi başladıktan sonra dosyalar arasında soruya yer açmak: yol haritasında.
- `scripts/olcum.mjs` (gecikme, model yükleme, VRAM) ve `scripts/davranis.mjs` (hitap, sınıf, kriz, bağlam, kaynak desteği, imza) betikleri eklendi.
- Etiketli gerçek ders veri seti (`docs/rag_ders_etiketli.json`, 28 soru) ile eşik ölçüldü; benzerlik eşiği 0,50'den 0,45'e indi (recall 0,71 → 0,77, korpus dışı sorularda boş dönme aynı).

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
