# Geliştirme yol haritası

| Öncelik | İş | Tamamlanma ölçütü |
|---|---|---|
| Tamamlandı | CLI kimliğini loopback'ten Windows kullanıcısı sınırına taşı | ACL'li `veri/cli.anahtar` ile; named pipe yerine dosya ACL'i kullanıldı (aynı güven sınırı, ek bağımlılık yok) |
| Tamamlandı | Hesap veri köküne ACL ve reparse denetimi, oturum rotasyonu ve deneme kotası | Birim testi ve canlı deneme: 5 hatadan sonra kilit, 24 saatlik rotasyon, `icacls` çıktısı |
| P2 | Deneme sayaçlarının kalıcı olması | Servis yeniden başlayınca sayaçlar sıfırlanıyor |
| P1 | Ortak ders korpusunun yanında özel indeksler | Kullanıcılar arası erişim testleri, çift yönlü yedekleme/geri yükleme |
| P1 | Prefill ve native yüklemede iptal, kabul thread'i ve worker yaşam döngüsü | Kopma, kapanış ve deadline ölçümleri |
| Tamamlandı | PDF süreç izolasyonu | Ayrı alt süreç, 60 sn süre sınırı; gerçek 6 PDF ile indeksleme |
| P2 | PDF alt sürecine bellek kotası (Windows Job Object) | Büyük bozuk PDF senaryosu |
| Tamamlandı | İndekslemeyi soru için kesmek | 366 parçalık indeksleme sürerken gelen soru bir grubu bekledi (ilk parça 2,75 sn, önce ~25 sn) |
| Tamamlandı | Native çökme izolasyonu (bekçi süreci) | Servis süreci zorla öldürüldü: 6,7 sn'de yeniden hazır; bekçi öldürülünce servis 1,2 sn'de kapandı |
| P2 | Adaptive Runtime (ilk adım: `--profil` ve q8_0 KV tamamlandı) | Katman/KV/bağlam matrisi, kısmi GPU offload ölçümü |
| P2 | Reranker ve spekülatif kod çözme | Ayrı küçük model indirilmesi gerekir; etiketli setle kalite ve gecikme ölçümü |
| P3 | int8 vektör ve HNSW | 10.000 parçanın altında tam tarama <7 ms; gerçek korpus büyüyünce |
| P2 | Model farkındalıklı scheduler | FIFO ile aynı iş akışı, bekleme üst sınırı, P95 ve model geçiş sayısı karşılaştırması |
| P2 | Self-Healing ve Chaos Lab | Önce mock worker, sonra named pipe ve Windows Job Object yaşam döngüsü. Heartbeat, backoff ve crash-loop üst sınırı. Job Object VRAM kotası sağlamaz |
| P2 | Flight Recorder | Kimlik doğrulamadan başlayan aşamalar, gerçek tokenizer sayısı, GPU/RAM/CPU örnekleri, iptal süresi, kalıcı log gerekiyorsa rotasyon |
| P2 | Truth Engine ve RAG kalibrasyonu | Etiketli gerçek veri, pasaj ve canlı sayfa kontrolü, insan etiketli iddia desteği ve çelişkiler |
| P3 | Opt-in kullanıcı hafızası ve Secure Vault | Görüntüle, düzenle, sil, devre dışı bırak. DPAPI/AEAD anahtar kurtarma testi. Şifreli snapshot için plaintext mmap varsayımını kaldır |
| P3 | Çok dilli üretim ve kişilik ölçümü | Göreve göre dil filtresi, sen/siz örnekleri ve kişilik/güvenlik etkileşimi testleri |

VRAM ölçümü model dosyasının boyutuyla sınırlanmamalı. GPU katmanı arttıkça gecikme azalabilir ve VRAM artar. Daha kısa bağlam KV maliyetini düşürür, uzun belgelerden alınabilecek bilgiyi azaltır. CPU offload VRAM'i düşürür ve süreyi artırabilir. Bunlar ölçülecek hipotezlerdir.
