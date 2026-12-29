# Benchmark sonuçları

Ortam Windows 11, Intel Core i7-13700H, RTX 3050 Laptop GPU (6.144 MiB), Rust 1.100.1 release. Ölçümler sentetik ve küçük servis yükü içindir. Tüm işlemci yükü izole edilmedi.

## Gerçek modellerle çıkarım (scripts/olcum.mjs)

Servis geçici dizinde, 3 kısa notla başlatılır. Her senaryo geçmişi biriken bir konuşmadır ve 2 kez tekrarlanır; değerler medyandır. Model yükleme, senaryodaki toplam model yükleme süresidir (servis log'undan). VRAM, nvidia-smi ile 200 ms'de bir örneklenen tepe değerdir. Ders: Qwen2.5-7B Q4_K_M, sohbet: Turkish-Llama-8B Q4_K_M, gömme: bge-m3 Q8_0.

| Senaryo | Önce: ilk parça / toplam (ms) | Sonra: ilk parça / toplam (ms) | Model yükleme önce → sonra (ms) |
|---|---:|---:|---:|
| ders_ardisik (3 ders sorusu) | 1.078 / 2.846 | 980 / 3.672 | 3.700 → 3.700 |
| sohbet_ardisik (3 sohbet mesajı) | 3.290 / 5.673 | 996 / 3.216 | 3.800 → 3.900 |
| gecisli (ders ↔ sohbet) | 3.938 / 6.598 | 3.539 / 6.561 | 15.000 → 14.800 |

Tepe VRAM 5.989 MB → 5.717 MB. "Sonra": kalıcı bağlam ve ortak önek önbelleği, q8_0 KV, flash attention, gömmeyle sınıflandırma. Sohbette ilk parça 3,3 kat hızlandı: sınıflandırma için model çağrısı çoğu mesajda kalktı, önceki tur KV önbelleğinden geliyor. Ders senaryosunda toplam süre cevap uzunluğuna bağlıdır (istekler arası üretilen token sayısı değişiyor); ilk parça yakın. Kararlı durumda ders sorusu ilk parçası ~840 ms ölçüldü. Geçişli senaryoyu model takası belirliyor (iki 4-5 GB model 6 GB'a birlikte sığmıyor).

### Eski ve yeni sürüm aynı betikle (kalan eksikler turu)

Önceki turda ders sorularında toplam süre artmıştı ve sebebi ölçülmemişti. `fbadb43` ayrı klasörde derlendi; iki sürüm aynı `olcum.mjs` ile (cevap uzunluğu ve akış hızı sütunlarıyla) 2 tekrar ölçüldü. Akış hızı = karakter / (toplam − ilk parça).

| Senaryo | Sürüm | İlk parça / toplam (ms) | Model yükleme (ms) | Cevap (karakter, medyan) | Akış (karakter/sn) |
|---|---|---:|---:|---:|---:|
| ders_ardisik | fbadb43 | 1.110 / 2.915 | 3.800 | 155 | 108 |
| ders_ardisik | 0771c36 | 1.008 / 3.693 | 3.800 | 200 | 106 |
| ders_ardisik | bu tur | 994 / 2.809 | 2.400 | 200 | 107 |
| sohbet_ardisik | fbadb43 | 3.420 / 5.291 | 4.000 | 186 | 102 |
| sohbet_ardisik | 0771c36 | 1.011 / 3.326 | 4.100 | 195 | 108 |
| sohbet_ardisik | bu tur | 975 / 3.720 | 2.600 | 229 | 108 |
| gecisli | fbadb43 | 4.145 / 7.474 | 15.600 | 244 | 108 |
| gecisli | 0771c36 | 3.711 / 5.681 | 15.600 | 168 | 106 |
| gecisli | bu tur | 2.512 / 4.666 | 10.100 | 164 | 103 |

Tepe VRAM: 5.957 → 5.693 → 5.685 MB. Akış hızı üç sürümde aynı; ders cevaplarının toplam süresindeki artış cevapların uzamasından (155 → 200 karakter). "Bu tur"daki model yükleme düşüşü mmap'in kapatılmasından: tek tekrarlı A/B'de model başına ~1,8 sn → ~1,3 sn (geçişli senaryoda 7,4 → 5,3 sn). Toplam süreler cevap uzunluğuna bağlı olduğundan tek başına karşılaştırılmamalı.

### Kesilebilir indeksleme

366 parçalık yeni not indekslenirken gelen sohbet mesajı: indeksleme ilk gruptan sonra kesildi (33 parça, 1,8 sn), soru 2,75 sn'de ilk parçayı aldı. Önceden soru indekslemenin bitmesini (~25 sn) bekliyordu. Kesme grubu sonra 16 parçaya indirildi (gömme zaten 16 diziyi tek decode'da işliyor).

f16 ve q8_0 KV aynı üretim hızını verdi (~33 token/sn); q8_0 tutuldu.

### Tek model (A/B)

`--sohbet-model ../models/qwen2.5-7b-instruct-q4_k_m.gguf` ile iki rol aynı dosyayı kullanır; model bir kez yüklenir.

| Senaryo | İlk parça / toplam (ms) | Model yükleme (ms) |
|---|---:|---:|
| ders_ardisik | 991 / 2.796 | 0 |
| sohbet_ardisik | 876 / 2.186 | 0 |
| gecisli | 1.150 / 3.320 | 0 |

Tepe VRAM 5.223 MB. Hız açıkça daha iyi, ama Qwen'in Türkçe sohbet kalitesi belirgin şekilde düşük: cümleler "Sen ..." ile garip başlıyor, küçük harfle başlayan cevaplar var, "motor"u tekrar tekrar "araba" sanıyor, "tamam teşekkürler"e ders anlatıyor. Varsayılan iki model olarak kaldı; tek model, hız öncelikliyse ya da zayıf donanımda (`--profil hafif`, 3B) kullanılır.

## İndeksleme

Gerçek ders notları (2 MD + 6 PDF, 189 sayfa), sıfırdan, parçalama v2: 73 parça, 4,0 sn (PDF metin çıkarımı dahil). Toplu gömme 40 metinde tekli gömmeden 2,2 kat hızlı (2,47 → 1,10 sn).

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
