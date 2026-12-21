# Benchmark sonuçları

Ortam Windows 11, Intel Core i7-13700H, RTX 3050 Laptop GPU (6.144 MiB), Rust 1.100.1 release. Ölçümler sentetik ve küçük servis yükü içindir. Tüm işlemci yükü izole edilmedi.

## Mmap vektör araması

1.024 boyutlu deterministik sentetik vektörler, K=4. Aynı skor dizisi üzerinde tam sıralama ve kısmi seçim denendi. Her boyutta iki ısınma ve on ölçüm, iki sıra dönüşümlü çalıştırıldı. P50 için nearest-rank kullanıldı. İlk K eşitliği, eşit skorların özgün indeks sırasıyla çözülmesi dahil test edildi.

| Vektör | Snapshot yazımı (ms) | Snapshot açılışı (ms) | Tam sıralama P50 (µs) | Kısmi seçim P50 (µs) |
|---:|---:|---:|---:|---:|
| 60 | 12 | 46 | 44 | 42 |
| 100 | 4 | 47 | 63 | 63 |
| 1.000 | 13 | 17 | 685 | 648 |
| 10.000 | 90 | 47 | 6.364 | 6.265 |
| 100.000 | 891 | 423 | 67.023 | 65.121 |

İlk uygulama denemesinde 100.000 vektörde tam sıralama 74.743 µs, kısmi seçimli uygulama yolu 148.061 µs ölçüldü. Bu ilk ölçüm, daha sonra ayrıştırılan sıralama mikrobenchmark'ından farklı uygulama maliyetleri içeriyordu. Kararlı uçtan uca kazanç gösterilemedi. Üretim tam sıralamayı koruyor. Açılış ölçümüne snapshot SHA-256 doğrulaması ve JSON çözme dahil.

~~~powershell
$env:CARGO_HOME = "C:/dev/cargo-home"
$env:YAKAMOZ_BENCH_100K = "1"
cargo test --offline --release --features gpu sentetik_vektor_benchmark -- --ignored --nocapture
~~~

## Bağlantı ve protokol testi

Yeni release, geçici hesap/indeks/not dizinlerinde çalıştı. bge-m3 Q8_0 ile iki küçük TXT indekslendi. Servis --gpu 0 ile açıldı. Başlangıç 2.971 ms ve sabit yanıt SSE yolu 4 ms ölçüldü. İkisi de üretim modeli benchmark'ı kapsamına girmez. Tablo, /api/durum için tek eşzamanlı istek patlamasında başarılı yanıtların gecikmesini gösterir.

| İstemci | Başarılı | Başarısız | P50 ms | P95 ms | P99 ms |
|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 0 | 1,5 | 1,5 | 1,5 |
| 5 | 5 | 0 | 4,8 | 5,6 | 5,6 |
| 10 | 10 | 0 | 7,0 | 8,1 | 8,1 |
| 25 | 25 | 0 | 14,6 | 17,4 | 17,8 |
| 50 | 32 | 18 | 25,4 | 29,9 | 30,2 |

32 bağlantı sınırı, 50 eşzamanlı bağlantıda fazlalığı kuyruklamadan kapatır. Kısa patlama, sürekli throughput ölçümü değildir. Tekrar için node scripts/smoke.mjs komutuna release exe ve model dizinini verin.

Eski servis için eşlenik yük sonucu yoktur. Model switching, tokenizer token/s, peak RAM/VRAM, GPU iptal süresi, animasyonun GPU maliyeti ve worker recovery ölçülmedi. Mevcut oturum GPU belleğinin önemli bölümünü kullanıyordu. RAG değerlendirmesi ayrı rapordadır.

## Gerçek model, CPU denemesi

Qwen2.5-3B-Instruct Q4_K_M, 8.192 context, GPU katmanı 0, bge-m3 Q8_0 arka plan indeksi ve aynı sentetik ekli istek. Her satır bir istektir. Cold, yeni süreçte ilk üretim modeli yüklemesini içerir. Warm, model bellekteyken aynı istektir. OS dosya önbelleği boşaltılmadı.

| İstek | İlk SSE parçası (ms) | Uçtan uca (ms) | SSE parçası |
|---|---:|---:|---:|
| Cold | 6.448 | 7.719 | 20 |
| Warm | 4.947 | 6.242 | 20 |

İkisi de TCP yanıtı içerdi ve terminal SSE olayıyla tamamlandı. Prompt/çıktı token sayısı ve peak kaynak kullanımı ölçülmedi. SSE parçası tokenizer token sayısı değildir. Tekrar için smoke betiğine exe ve model dizininin ardından Qwen 3B GGUF yolunu verin.
