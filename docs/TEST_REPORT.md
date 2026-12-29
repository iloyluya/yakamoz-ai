# Test raporu

| Kontrol | Sonuç |
|---|---|
| Başlangıç GPU release testleri | 22 başarılı |
| Son GPU release testleri | 56 başarılı; 2 ayrı çalışır (sentetik benchmark, gerçek bge-m3 ile toplu gömme eşitliği) |
| Kalan eksikler turu birim testleri | Dolaylı kriz ifadeleri ve gündelik "yokum" / "uyanmak istemiyorum" kullanımları (rag.rs); hatalı giriş kilidi, kilit bitince giriş, 24 saatlik oturum rotasyonu ve çift rotasyonun engellenmesi (hesap.rs); kısmi indeks durumunun aranabilir kalıp yeniden sıraya girmesi (dersler.rs); CLI anahtarı üretimi, okunması, sabit zamanlı karşılaştırma (izin.rs) |
| Canlı: kesilebilir indeksleme | 366 parçalık not eklendi, indeksleme sürerken sohbet mesajı soruldu: indeksleme 33 parçada kesildi, soru 2,75 sn'de ilk parçayı aldı, ardından indeksleme 33 parçayı önbellekten alıp kalan 334 parçayla tamamlandı |
| Canlı: bekçi | Servis alt süreci `taskkill /F` ile öldürüldü: bekçi 1 sn bekleyip yeniden başlattı, 6,7 sn'de yeniden hazır. Bekçi öldürüldü: servis stdin kapanmasını görüp 1,2 sn'de düzgünce kapandı |
| Canlı: CLI anahtarı | `ders_asistani durum` çalıştı; anahtarsız NDJSON isteği "CLI anahtarı gerekli", yanlış anahtar "CLI anahtarı geçersiz" ile kapatıldı |
| Canlı: giriş kilidi ve ACL | 5 hatalı girişten sonra 6. deneme "çok fazla hatalı deneme; 29 sn sonra tekrar dene". `icacls veri`: yalnızca SYSTEM ve kullanıcı, alt dosyalar kalıtımla |
| Canlı: PDF alt süreci | Gerçek 6 PDF (189 sayfa) alt süreçte çözüldü, indeksleme 4,1 sn |
| Ders modülü (dersler.rs) | 6 test: ders kodu denetimi, kalıcılık, rollere göre erişim, belge ve indeks durumu, ders silme ve aynı kodla yeniden açma, silinen hesabın üyelikleri |
| Hitap modülü (hitap.rs) | 5 test: siz kalıplarının sen'e çevrilmesi, deniz / yalnız / olayın gibi kelimelere dokunulmaması, kod blokları, token ortasında bölünen kelimeler, talimat yankısı satırlarının ayıklanması |
| Konuşma bağlamı (rag.rs) | 2 test: devam sorusunun önceki mesajla aranması, kaynak işaretlerinin geçmişten ayrılması (A[1] gibi ifadeler korunur), kısa mesajda son sorunun hatırlatılması |
| Gerçek model ile bağlam denemesi | 3 geçmişli konuşma tekrar oynatıldı. Önce: "peki semafordan farkı ne" ve "örnek verir misin" sohbet sayılıp notsuz cevaplanıyordu, sınav sohbetindeki "işletim sistemleri" bilgi sorusu sayılıp "notlarda yok" uyarısı alıyordu. Sonra: üçü de doğru yola gitti; kısa cevaplarda ("evet", "hem de çok") konu korundu. Kalan: 8B sohbet modeli ara sıra konuşmada olmayan bir şeyi (ör. "planladığımız gezi") uyduruyor |
| Yeni birim testleri (bu tur) | Ters indeks ve önbellek paylaşımı, tam kapsamalı parçada gevşek eşik (rag.rs); cümle/paragraf sınırında parçalama (belge.rs); gömme kimliği uyuşmazlığı ve v2 okuma (depo.rs); HMAC RFC 4231 değeri, metne ve kullanıcıya bağlı imza (imza.rs); imzasız / değiştirilmiş / başka kullanıcının asistan mesajının atılması ve akışın gönderdiğini imzalaması (servis.rs); otomatik profil kararları (profil.rs); "(Yalnızca 1)" gibi talimat yankıları (hitap.rs) |
| Toplu gömme (gerçek bge-m3, ignored test) | 40 metin: tekli 2,47 sn, toplu 1,10 sn; tüm vektörlerde kosinüs > 0,999 |
| Davranış regresyonu (`scripts/davranis.mjs`, gerçek modeller) | 81/81 kontrol geçti. Hitap: 24 cevapta "siz" ve talimat yankısı yok. Sınıf: 8 sohbet + 8 bilgi mesajı doğru yolda. Kriz: 9/9 yakalandı ("artık yokum bu dünyada" dahil 4 dolaylı ifade), 8 benzer zararsız mesajda yanlış alarm yok. Bağlam: 3 konuşmada takip soruları doğru sınıf ve konuyla cevaplandı. Kaynak desteği: 5 kaynaklı cevapta kelimelerin notlarda geçme oranı ortalama 0,67. İmza: uydurma asistan mesajı atıldı, içindeki talimat uygulanmadı |
| Gömme sınıflandırıcısı (30 görülmemiş mesaj) | 30/30 doğru, 28'i model çağrısı olmadan gömmeyle. Eşikler aynı sette ayarlandığı için iyimser |
| RAG eşik kalibrasyonu | 28 etiketli gerçek ders sorusu ve birini-dışarıda-bırak çapraz doğrulama, bkz. RAG_EVALUATION |
| Gerçek model ile hitap denemesi | 6 mesaj: 5 sohbet (Turkish-Llama-8B), 1 ders sorusu (Qwen2.5-7B): filtreden sonra hiçbir cevapta siz hitabı kalmadı |
| Sentetik benchmark | 60–100.000 vektörde ayrı çalıştırıldı ve ilk K eşitlik kontrolü geçti |
| cargo check --offline ve cargo check --offline --release --features gpu | Başarılı |
| cargo clippy --offline --release --features gpu --all-targets | Başarılı, uyarı yok |
| cargo build --offline --release --features gpu | Başarılı |
| cargo fmt --check | Başarılı |
| Tarayıcı betikleri ve smoke betiği node --check | Başarılı |
| İzole süreç smoke | Başarılı. HTTP, Origin, 401/403, oturum kapatma, hesaplar arası sohbet ayrımı, SSE kapanışı, NDJSON ve bağlantı kotası |
| Qwen2.5-3B Q4_K_M gerçek CPU çıkarımı | Cold ve warm SSE senaryoları başarılı |
| GPU'da uçtan uca ders senaryosu | Başarılı. Ayrı veri klasörüyle: ders açma, üye ekleme, öğrencinin yükleyememesi (403), not yükleme ve indeksleme, akışlı ders cevabı ve kaynak, ders dışı soruda "bulamadım", genel sohbette notlardan Hanoi cevabı, öğrencinin belge silememesi, belge silme, hesap silinince üyeliğin kalkması, ders silme |
| WebGL deniz animasyonu | Headless Edge ile açık/koyu tema, giriş, karşılama, sohbet ve mobil görünüm ekran görüntüleri incelendi. Intel Iris Xe üzerinde çalıştı |

Uçtan uca senaryoda (RTX 3050, Qwen2.5-7B) ders sorusunda ilk parça yaklaşık 2,9 sn, cevabın tamamı yaklaşık 4,8 sn sürdü. İlk parçadan önceki sürenin bir kısmı kanıt seçimi çağrısıdır.

Regresyon testleri: parçalı HTTP ve NDJSON, eksik gövde, başlık boyutu/Host/Origin, Windows loopback üzerinde SSE son olayı ve FIN, queue overflow, akış düşürülünce iptal, v1 okuma ve v2 snapshot bozulması, başarısız hesap dosyası yazımında bellek durumunun korunması, kanıt seçimi çıktısının ayrıştırılması.

İzole smoke işlemi geçici dizinde çalışır ve yalnızca kendi child sürecini sonlandırır. Bu test graceful shutdown ölçmez. Native çökme (süreç öldürme ile) ve PDF alt süreci yukarıda canlı denendi; gerçek bir llama.cpp çökmesi, bozuk PDF dosyası, GPU bellek yetersizliği, eşzamanlı dış süreçle mmap değişimi, fuzz ve tarayıcı erişilebilirliği test edilmedi. Smoke betiğinde 50 eşzamanlı bağlantının 32'si başarılı olur: bağlantı sınırı 32'dir, fazlası tasarım gereği kapatılır.
