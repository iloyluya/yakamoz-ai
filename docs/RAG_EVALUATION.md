# RAG değerlendirmesi

Üretim hibrit aramada cosine similarity 0,45 eşiğini kullanıyor (önceden 0,50; aşağıdaki etiketli ölçümle değişti). Tüm sorgu terimlerini içeren parçalarda eşik 0,10 gevşetilir. Ara komutu BM25 ve cosine sıralamasını RRF ile birleştiren hibrit yolu `--hibrit` ile sunar. RRF adaylarında kaynak/sayfa/metin tekrarları temizlenir. Sonuç JSON'undaki cosine, semantik benzerlik ölçer. Doğruluk yüzdesi olarak sunulmaz.

[scripts/rag_eval.py](../scripts/rag_eval.py), aynı snapshot ve embedding modeli üzerinde vector ve hybrid yöntemlerini eşiksiz, 0,40, 0,50 ve 0,60 ile çalıştırır. Varsayılan K 4. JSON özeti ve soru düzeyinde CSV üretir. El ile etiketlenecek format [rag_ornek.json](rag_ornek.json) içinde. Örnek sentetiktir. Her soru için ilgili belge yolları ve PDF sayfaları girilir. Boş liste, korpusta ilgili sayfa bulunmadığı anlamına gelir. Eşleşen sayfa aralıkları tekrarlı isabet sayılmaz.

~~~powershell
python scripts/rag_eval.py docs/rag_ornek.json --exe C:/dev/ders-audit-artifacts/release/ders_asistani.exe --indeks <sentetik-indeks> --gomme-model ../models/bge-m3-Q8_0.gguf --out <cikti-oneki>
~~~

Precision@K isabet/K, Recall@K bulunan etiket/toplam etiket ve MRR ilk isabetin ters sırasıdır. Pozitif etiketi olmayan sorularda recall N/A. Retrieval abstention, sıralama çıktısının boş olmasıyla hesaplanır. Modelin gerçekten çekimser kalması, Citation Accuracy, Faithfulness, Context Precision/Recall ve Answer Relevancy için elle etiketlenmiş cevap, iddia ve kanıt gerekir. Uygulama atıf numaralarını bağlamla karşılaştırır ve pasajı gösterir. Canlı belge içeriği, iddia desteği ve çelişki denetimi ayrı aşamadır.

## Sentetik çalıştırma

İki kısa TXT ve üç soru ile deney döngüsü çalıştırıldı. Vector ve hybrid bu küçük veri setinde aynı sonuçları verdi. 0,40, 0,50 ve 0,60, iki etiketli sayfayı buldu ve belge dışı soruda sonuç döndürmedi. Eşiksiz koşulda belge dışı soruya da sonuç geldi. Etiketli gerçek ders veri seti bulunmadığı için 0,50 kalibrasyonu ve hibrit kalite artışı çıkarılamaz. [JSON](rag_sentetik_sonuc.json) · [CSV](rag_sentetik_sonuc.csv)

## Gerçek ders notlarıyla etiketli ölçüm

[rag_ders_etiketli.json](rag_ders_etiketli.json): YAZ 315 Algoritma Analizi PDF'lerinden (6 dosya, 189 sayfa, parçalama v2 ile 73 parça) elle etiketlenmiş 23 soru ve 5 korpus dışı soru. ders_02 ile ders_03'te tekrarlanan slaytlar iki dosyada da etiketlidir. K=4, bge-m3 Q8_0.

| Yöntem | Eşik | Precision@4 | Recall@4 | MRR | Doğru boş dönme |
|---|---:|---:|---:|---:|---:|
| vector | yok | 0,35 | 0,75 | 0,71 | 0,82 |
| vector | 0,45 | 0,35 | 0,75 | 0,71 | 0,93 |
| vector | 0,50 | 0,34 | 0,74 | 0,71 | 0,93 |
| vector | 0,60 | 0,28 | 0,57 | 0,61 | 0,86 |
| hybrid | yok | 0,35 | 0,77 | 0,75 | 0,82 |
| hybrid | 0,40 | 0,35 | 0,77 | 0,75 | 0,93 |
| **hybrid** | **0,45** | **0,35** | **0,77** | **0,75** | **0,93** |
| hybrid | 0,50 | 0,33 | 0,71 | 0,73 | 0,93 |
| hybrid | 0,55 | 0,32 | 0,70 | 0,73 | 0,96 |
| hybrid | 0,60 | 0,29 | 0,62 | 0,66 | 0,89 |

Hibrit arama, vektör aramadan recall ve MRR'de biraz önde. 0,45, recall kaybı olmadan boş dönmeyi en iyi koruyan eşik. Precision@4'ün düşük olması, birçok sorunun tek ilgili sayfası olmasındandır (4 sonuçtan en fazla 1'i isabet olabilir). Eşik aynı 28 soruda seçildiği için bu tablo iyimserdir. Üretimde asıl eleme sonraki kanıt seçimi adımında yapılır.

### Çapraz doğrulama

[scripts/esik_capraz.py](../scripts/esik_capraz.py) birini-dışarıda-bırak (leave-one-out) doğrulaması yapar: her soru için eşik yalnızca diğer 27 soruda seçilir (ölçüt: korpus içi ortalama recall + doğru boş dönme oranı; eşitlikte yüksek eşik), sonra o soruda ölçülür. Model yeniden çalıştırılmaz, soru başına CSV kullanılır. Sonuç: [rag_ders_capraz.txt](rag_ders_capraz.txt).

| Yöntem | Ölçüm | Recall@4 | MRR | Doğru boş dönme |
|---|---|---:|---:|---:|
| hybrid | tüm sette seçilen 0,45 (iyimser) | 0,77 | 0,75 | 0,93 |
| hybrid | çapraz doğrulama | 0,725 | 0,73 | 0,89 |
| vector | tüm sette seçilen 0,45 (iyimser) | 0,75 | 0,71 | 0,93 |
| vector | çapraz doğrulama | 0,74 | 0,71 | 0,93 |

28 katın 27'sinde yine 0,45 seçildi (hybrid'de bir katta 0,55, vector'da bir katta 0,50): eşik seçimi tek sorulara bağlı değil, kararlı. Görülmemiş sorularda beklenen başarı çapraz doğrulama satırlarıdır. 28 soru küçük bir örneklemdir; tek bir sorunun değişmesi recall'ı ~0,04 oynatır. [JSON](rag_ders_sonuc.json) · [CSV](rag_ders_sonuc.csv)
