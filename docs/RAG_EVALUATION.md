# RAG değerlendirmesi

Üretim, cosine similarity 0,50 eşiğini koruyor. Ara komutu BM25 ve cosine sıralamasını RRF ile birleştiren deneysel hibrit yol sunuyor. RRF adaylarında kaynak/sayfa/metin tekrarları temizlenir. Sonuç JSON'undaki cosine, semantik benzerlik ölçer. Doğruluk yüzdesi olarak sunulmaz.

[scripts/rag_eval.py](../scripts/rag_eval.py), aynı snapshot ve embedding modeli üzerinde vector ve hybrid yöntemlerini eşiksiz, 0,40, 0,50 ve 0,60 ile çalıştırır. Varsayılan K 4. JSON özeti ve soru düzeyinde CSV üretir. El ile etiketlenecek format [rag_ornek.json](rag_ornek.json) içinde. Örnek sentetiktir. Her soru için ilgili belge yolları ve PDF sayfaları girilir. Boş liste, korpusta ilgili sayfa bulunmadığı anlamına gelir. Eşleşen sayfa aralıkları tekrarlı isabet sayılmaz.

~~~powershell
python scripts/rag_eval.py docs/rag_ornek.json --exe C:/dev/ders-audit-artifacts/release/ders_asistani.exe --indeks <sentetik-indeks> --gomme-model ../models/bge-m3-Q8_0.gguf --out <cikti-oneki>
~~~

Precision@K isabet/K, Recall@K bulunan etiket/toplam etiket ve MRR ilk isabetin ters sırasıdır. Pozitif etiketi olmayan sorularda recall N/A. Retrieval abstention, sıralama çıktısının boş olmasıyla hesaplanır. Modelin gerçekten çekimser kalması, Citation Accuracy, Faithfulness, Context Precision/Recall ve Answer Relevancy için elle etiketlenmiş cevap, iddia ve kanıt gerekir. Uygulama atıf numaralarını bağlamla karşılaştırır ve pasajı gösterir. Canlı belge içeriği, iddia desteği ve çelişki denetimi ayrı aşamadır.

## Sentetik çalıştırma

İki kısa TXT ve üç soru ile deney döngüsü çalıştırıldı. Vector ve hybrid bu küçük veri setinde aynı sonuçları verdi. 0,40, 0,50 ve 0,60, iki etiketli sayfayı buldu ve belge dışı soruda sonuç döndürmedi. Eşiksiz koşulda belge dışı soruya da sonuç geldi. Etiketli gerçek ders veri seti bulunmadığı için 0,50 kalibrasyonu ve hibrit kalite artışı çıkarılamaz. [JSON](rag_sentetik_sonuc.json) · [CSV](rag_sentetik_sonuc.csv)
