# Test raporu

| Kontrol | Sonuç |
|---|---|
| Başlangıç GPU release testleri | 22 başarılı |
| Son GPU release testleri | 31 başarılı, 1 sentetik benchmark ayrı çalışır |
| Sentetik benchmark | 60–100.000 vektörde ayrı çalıştırıldı ve ilk K eşitlik kontrolü geçti |
| cargo check --offline ve cargo check --offline --release --features gpu | Başarılı |
| cargo clippy --offline --release --features gpu --all-targets | Başarılı. Mevcut iki RAG fonksiyonu için argüman sayısı uyarısı var |
| cargo build --offline --release --features gpu | Varsayılan exe çalışan servis tarafından kilitli. Aynı derleme cache'i ve C:/dev/ders-audit-artifacts hedefiyle başarılı |
| cargo fmt --check | Başarısız. Başlangıçtan gelen biçim farkları değiştirilmeyen llm.rs dahil devam ediyor |
| Tarayıcı betiği ve smoke betiği node --check | Başarılı |
| İzole süreç smoke | Başarılı. HTTP, Origin, 401/403, oturum kapatma, hesaplar arası sohbet ayrımı, SSE kapanışı, NDJSON ve bağlantı kotası |
| Qwen2.5-3B Q4_K_M gerçek CPU çıkarımı | Cold ve warm SSE senaryoları başarılı |
| Donanımda GPU model çıkarımı ve WebGL görsel testi | Çalıştırılmadı |

Yeni regresyonlar parçalı HTTP ve NDJSON, eksik gövde, başlık boyutu/Host/Origin, Windows loopback üzerinde SSE son olayı ve FIN, queue overflow, akış düşürülünce iptal, v1 okuma ve v2 snapshot bozulması, başarısız hesap dosyası yazımında bellek durumunun korunması ve kaynak numarası ayrıştırmadır.

Izole smoke işlemi geçici dizinde çalışır ve yalnızca kendi child sürecini sonlandırır. Bu test graceful shutdown ölçmez. Native çökme, GPU bellek yetersizliği, PDF worker izolasyonu, eşzamanlı dış süreçle mmap değişimi, fuzz ve tarayıcı erişilebilirliği henüz test edilmedi.
