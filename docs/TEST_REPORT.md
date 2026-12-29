# Test raporu

| Kontrol | Sonuç |
|---|---|
| Başlangıç GPU release testleri | 22 başarılı |
| Son GPU release testleri | 44 başarılı, 1 sentetik benchmark ayrı çalışır |
| Ders modülü (dersler.rs) | 6 test: ders kodu denetimi, kalıcılık, rollere göre erişim, belge ve indeks durumu, ders silme ve aynı kodla yeniden açma, silinen hesabın üyelikleri |
| Hitap modülü (hitap.rs) | 5 test: siz kalıplarının sen'e çevrilmesi, deniz / yalnız / olayın gibi kelimelere dokunulmaması, kod blokları, token ortasında bölünen kelimeler, talimat yankısı satırlarının ayıklanması |
| Konuşma bağlamı (rag.rs) | 2 test: devam sorusunun önceki mesajla aranması, kaynak işaretlerinin geçmişten ayrılması (A[1] gibi ifadeler korunur), kısa mesajda son sorunun hatırlatılması |
| Gerçek model ile bağlam denemesi | 3 geçmişli konuşma tekrar oynatıldı. Önce: "peki semafordan farkı ne" ve "örnek verir misin" sohbet sayılıp notsuz cevaplanıyordu, sınav sohbetindeki "işletim sistemleri" bilgi sorusu sayılıp "notlarda yok" uyarısı alıyordu. Sonra: üçü de doğru yola gitti; kısa cevaplarda ("evet", "hem de çok") konu korundu. Kalan: 8B sohbet modeli ara sıra konuşmada olmayan bir şeyi (ör. "planladığımız gezi") uyduruyor |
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

İzole smoke işlemi geçici dizinde çalışır ve yalnızca kendi child sürecini sonlandırır. Bu test graceful shutdown ölçmez. Native çökme, GPU bellek yetersizliği, PDF worker izolasyonu, eşzamanlı dış süreçle mmap değişimi, fuzz ve tarayıcı erişilebilirliği henüz test edilmedi.
