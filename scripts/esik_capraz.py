"""Benzerlik eşiğinin birini-dışarıda-bırak (leave-one-out) çapraz doğrulaması.

Eşik etiketli setin tamamında seçilirse aynı sette ölçülen başarı iyimser olur. Burada her
soru için eşik YALNIZCA diğer sorularda seçilir, sonra o tek soruda ölçülür; ortalamalar
görülmemiş soru başarısının yansız bir tahminidir.

Seçim ölçütü: (korpus içi sorularda ortalama recall@k) + (tüm sorularda doğru boş dönme oranı).
Eşitlikte yüksek eşik seçilir (yanlış kaynak göstermek, boş dönmekten daha kötü).

Kullanım: python scripts/esik_capraz.py docs/rag_ders_sonuc.csv [--yontem hybrid]
Girdi, scripts/rag_eval.py'nin soru başına CSV çıktısıdır; model yeniden çalıştırılmaz.
"""
import argparse
import csv
import statistics
from collections import Counter, defaultdict
from pathlib import Path


def oku(yol, yontem):
    # satirlar[esik][soru] = (recall veya None, mrr, boş dönme doğru mu)
    satirlar = defaultdict(dict)
    with open(yol, encoding="utf-8-sig", newline="") as f:
        for r in csv.DictReader(f):
            if r["method"] != yontem or r["threshold"] == "none":
                continue
            recall = float(r["recall_at_k"]) if r["recall_at_k"] else None
            satirlar[r["threshold"]][r["id"]] = (
                recall,
                float(r["mrr"]),
                r["retrieval_abstention_correct"] == "True",
            )
    return satirlar


def olcut(satirlar, esik, sorular):
    recall = [satirlar[esik][q][0] for q in sorular if satirlar[esik][q][0] is not None]
    bos = [satirlar[esik][q][2] for q in sorular]
    return (statistics.mean(recall) if recall else 0.0) + statistics.mean(bos)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("csv", type=Path)
    p.add_argument("--yontem", default="hybrid")
    a = p.parse_args()
    satirlar = oku(a.csv, a.yontem)
    esikler = sorted(satirlar, key=float)
    sorular = sorted(satirlar[esikler[0]])

    secilenler = Counter()
    recall, mrr, bos = [], [], []
    for q in sorular:
        digerleri = [x for x in sorular if x != q]
        en_iyi = max(esikler, key=lambda e: (round(olcut(satirlar, e, digerleri), 9), float(e)))
        secilenler[en_iyi] += 1
        r, m, b = satirlar[en_iyi][q]
        if r is not None:
            recall.append(r)
        mrr.append(m)  # MRR tüm sorular üzerinden (korpus dışı = 0), önceki raporlarla aynı
        bos.append(b)

    tum = max(esikler, key=lambda e: (round(olcut(satirlar, e, sorular), 9), float(e)))
    r_tum = [satirlar[tum][q][0] for q in sorular if satirlar[tum][q][0] is not None]
    m_tum = [satirlar[tum][q][1] for q in sorular]
    b_tum = [satirlar[tum][q][2] for q in sorular]

    print(f"yöntem={a.yontem} soru={len(sorular)} (korpus içi {len(recall)})")
    print(f"tüm sette seçilen eşik={tum}: recall={statistics.mean(r_tum):.3f} "
          f"mrr={statistics.mean(m_tum):.3f} bos_donme={statistics.mean(b_tum):.3f}  (iyimser)")
    print(f"çapraz doğrulama (LOO):        recall={statistics.mean(recall):.3f} "
          f"mrr={statistics.mean(mrr):.3f} bos_donme={statistics.mean(bos):.3f}")
    print("katlarda seçilen eşikler: " + ", ".join(f"{e}×{n}" for e, n in sorted(secilenler.items())))


if __name__ == "__main__":
    main()
